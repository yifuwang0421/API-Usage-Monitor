use async_trait::async_trait;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::time::Duration;

use crate::cache;
use crate::models::{DailyUsage, Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

/// OpenRouter 用量与限速查询
/// GET https://openrouter.ai/api/v1/credits
///   { "data": { "total_credits": 100.0, "total_usage": 23.45 } }  // 充值总额、累计消耗
/// GET https://openrouter.ai/api/v1/key
///   { "data": { "label": "...", "limit": 100.0, "limit_remaining": 80.0,
///               "usage_monthly": 12.34, "usage": 23.45,
///               "is_management_key": true, "is_free_tier": false, "rate_limit": {...} } }
/// GET https://openrouter.ai/api/v1/activity  (仅 management key 可访问)
///   { "data": [ { "date":"2026-05-28 00:00:00", "model":"qwen/...", "usage":0.0007,
///                 "requests":2, "prompt_tokens":775, "completion_tokens":227,
///                 "reasoning_tokens":196, ... } ] }
pub struct OpenRouterProvider;

#[derive(serde::Deserialize)]
struct CreditsResp {
    data: Option<CreditsData>,
}
#[derive(serde::Deserialize)]
struct CreditsData {
    #[serde(default)]
    total_credits: f64,
    #[serde(default)]
    total_usage: f64,
}

#[derive(serde::Deserialize)]
struct KeyResp {
    data: Option<KeyData>,
}
#[derive(serde::Deserialize)]
struct KeyData {
    #[serde(default)]
    limit: Option<f64>,
    #[serde(default)]
    limit_remaining: Option<f64>,
    /// 本月用量（美元）
    #[serde(default)]
    usage_monthly: Option<f64>,
}

/// /activity 响应：按日×模型的用量明细（仅 management key 可访问）
#[derive(serde::Deserialize)]
struct ActivityResp {
    #[serde(default)]
    data: Vec<ActivityItem>,
}
#[derive(serde::Deserialize)]
struct ActivityItem {
    /// "2026-05-28 00:00:00"
    #[serde(default)]
    date: String,
    /// 美元消耗
    #[serde(default)]
    usage: f64,
    #[serde(default)]
    requests: f64,
    #[serde(default)]
    prompt_tokens: f64,
    #[serde(default)]
    completion_tokens: f64,
    #[serde(default)]
    reasoning_tokens: f64,
}

const OPENROUTER_REQUEST_ATTEMPTS: usize = 2;

async fn fetch_endpoint<T: DeserializeOwned>(
    client: &reqwest::Client,
    key: &str,
    endpoint: &str,
) -> Result<T, String> {
    let url = format!("https://openrouter.ai/api/v1/{endpoint}");
    let mut last_error = String::new();

    for attempt in 0..OPENROUTER_REQUEST_ATTEMPTS {
        match client.get(&url).bearer_auth(key).send().await {
            Ok(response) => {
                let status = response.status();
                if !status.is_success() {
                    let retryable =
                        status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
                    let body = response.text().await.unwrap_or_default();
                    let body = body.chars().take(160).collect::<String>();
                    last_error = if endpoint == "activity"
                        && status == reqwest::StatusCode::FORBIDDEN
                    {
                        "HTTP 403（每日明细需要 OpenRouter Management Key）".into()
                    } else if body.is_empty() {
                        format!("HTTP {status}")
                    } else {
                        format!("HTTP {status}: {body}")
                    };

                    if retryable && attempt + 1 < OPENROUTER_REQUEST_ATTEMPTS {
                        tokio::time::sleep(Duration::from_millis(350)).await;
                        continue;
                    }
                    return Err(last_error);
                }

                match response.json::<T>().await {
                    Ok(body) => return Ok(body),
                    Err(error) => {
                        last_error = format!("响应解析失败: {error}");
                        if attempt + 1 < OPENROUTER_REQUEST_ATTEMPTS {
                            tokio::time::sleep(Duration::from_millis(350)).await;
                            continue;
                        }
                        return Err(last_error);
                    }
                }
            }
            Err(error) => {
                last_error = format!("请求失败: {error}");
                if attempt + 1 < OPENROUTER_REQUEST_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                }
            }
        }
    }

    Err(last_error)
}

fn cached_metrics(snapshot: Option<&UsageSnapshot>, keys: &[&str]) -> Vec<Metric> {
    snapshot
        .map(|snapshot| {
            snapshot
                .metrics
                .iter()
                .filter(|metric| keys.contains(&metric.key.as_str()))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn merge_metric_section(
    fresh: Result<Vec<Metric>, String>,
    cached: Option<&UsageSnapshot>,
    keys: &[&str],
    endpoint: &str,
    errors: &mut Vec<String>,
) -> (Vec<Metric>, bool) {
    match fresh {
        Ok(metrics) => (metrics, false),
        Err(error) => {
            log::warn!("[Openrouter] /{endpoint} {error}");
            errors.push(format!("/{endpoint}: {error}"));
            let fallback = cached_metrics(cached, keys);
            let used_cache = !fallback.is_empty();
            (fallback, used_cache)
        }
    }
}

/// 将 /activity 明细按日聚合为最近 30 天每日用量（供柱状图）
/// OpenRouter 的 /activity 返回账户全部历史明细（不支持按时间范围过滤），
/// 这里取最近 30 天，避免本月无用量时图表为空。
/// 模型不固定，不像 DeepSeek 区分 Flash/Pro，因此全部 token 归入 flashTokens，
/// proTokens 置 0；totalCost 取当日 usage 之和。
fn build_daily_usage(items: &[ActivityItem]) -> Vec<DailyUsage> {
    // 截止日期：今天；起点：30 天前
    let now = chrono::Utc::now();
    let cutoff = now - chrono::Duration::days(30);
    let mut by_day: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new(); // (tokens, cost, requests)
    for it in items {
        // date 形如 "2026-05-28 00:00:00"，取前 10 位作 YYYY-MM-DD
        let day_str = it.date.get(..10).unwrap_or(&it.date);
        let day = match chrono::NaiveDate::parse_from_str(day_str, "%Y-%m-%d") {
            Ok(d) => d,
            Err(_) => continue,
        };
        if day < cutoff.date_naive() {
            continue;
        }
        let tokens = it.prompt_tokens + it.completion_tokens + it.reasoning_tokens;
        let e = by_day.entry(day_str.to_string()).or_insert((0.0, 0.0, 0.0));
        e.0 += tokens;
        e.1 += it.usage;
        e.2 += it.requests;
    }
    by_day
        .into_iter()
        .map(|(date, (tokens, cost, _req))| DailyUsage {
            date,
            flash_tokens: tokens,
            flash_cache_hit: 0.0,
            flash_cache_miss: 0.0,
            flash_response: 0.0,
            pro_tokens: 0.0,
            pro_cache_hit: 0.0,
            pro_cache_miss: 0.0,
            pro_response: 0.0,
            total_tokens: tokens,
            total_cost: cost,
        })
        .collect()
}

#[async_trait]
impl Provider for OpenRouterProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Openrouter
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Openrouter;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        let client = proxy::build_client();
        let cached = cache::read_cache(&v);

        // 三个端点并行请求；每个端点独立重试，并在失败时仅回退自己的缓存分区。
        let credits_fut = fetch_endpoint::<CreditsResp>(&client, &key, "credits");
        let key_fut = fetch_endpoint::<KeyResp>(&client, &key, "key");
        let activity_fut = fetch_endpoint::<ActivityResp>(&client, &key, "activity");

        let (credits_res, key_res, activity_res) = tokio::join!(credits_fut, key_fut, activity_fut);

        let credits_metrics = credits_res
            .and_then(|body| body.data.ok_or_else(|| "响应缺少 data".to_string()))
            .map(|credits| {
                // 账户余额 = 充值总额 - 累计消耗（来自 /credits），单位美元
                // key 对齐 DeepSeek 的 "total"，便于前端复用余额/消耗双卡片布局
                let remaining = (credits.total_credits - credits.total_usage).max(0.0);
                cache::append_history(&v, "total", remaining);
                let trend = cache::read_history(&v, "total", 24);
                vec![Metric {
                    key: "total".into(),
                    display_name: "账户余额".into(),
                    kind: MetricKind::Balance {
                        amount: remaining,
                        currency: "USD".into(),
                    },
                    resets_at: None,
                    category: None,
                    trend,
                }]
            });

        let key_metrics = key_res
            .and_then(|body| body.data.ok_or_else(|| "响应缺少 data".to_string()))
            .map(|k| {
                let mut metrics = Vec::new();
                // 本月消耗（来自 /key 的 usage_monthly），单位美元
                // key 对齐 DeepSeek 的 "total_cost"，前端双卡片布局复用
                // usage_monthly 可能为 null（API 有时返回 null 而非 0），此时仍展示卡片。
                let monthly = k.usage_monthly.unwrap_or(0.0);
                cache::append_history(&v, "total_cost", monthly);
                let trend = cache::read_history(&v, "total_cost", 24);
                metrics.push(Metric {
                    key: "total_cost".into(),
                    display_name: "本月消耗".into(),
                    kind: MetricKind::Amount {
                        used: monthly,
                        limit: 0.0,
                        unit: "$".into(),
                    },
                    resets_at: None,
                    category: None,
                    trend,
                });

                // key 限额（若该 key 设置了消费上限，作为附加指标保留）
                if let (Some(limit), Some(remaining)) = (k.limit, k.limit_remaining) {
                    if limit > 0.0 {
                        let used_pct =
                            ((limit - remaining) / limit * 100.0).clamp(0.0, 100.0);
                        cache::append_history(&v, "limit_pct", used_pct);
                        let trend = cache::read_history(&v, "limit_pct", 24);
                        metrics.push(Metric {
                            key: "limit".into(),
                            display_name: "key 限额".into(),
                            kind: MetricKind::Percentage { used_pct },
                            resets_at: None,
                            category: None,
                            trend,
                        });
                    }
                }
                metrics
            });

        let mut errors = Vec::new();
        let (mut metrics, used_credits_cache) = merge_metric_section(
            credits_metrics,
            cached.as_ref(),
            &["total"],
            "credits",
            &mut errors,
        );
        let (mut key_metrics, used_key_cache) = merge_metric_section(
            key_metrics,
            cached.as_ref(),
            &["total_cost", "limit"],
            "key",
            &mut errors,
        );
        metrics.append(&mut key_metrics);

        let (daily_usage, used_activity_cache) = match activity_res {
            Ok(body) => {
                let daily_usage = build_daily_usage(&body.data);
                if daily_usage.is_empty() {
                    log::info!("[{v:?}] /activity 近 30 个已完成 UTC 日无每日数据");
                    (None, false)
                } else {
                    (Some(daily_usage), false)
                }
            }
            Err(error) => {
                log::warn!("[{v:?}] /activity {error}");
                errors.push(format!("/activity: {error}"));
                let fallback = cached.as_ref().and_then(|snapshot| snapshot.daily_usage.clone());
                let used_cache = fallback.is_some();
                (fallback, used_cache)
            }
        };

        if metrics.is_empty() && daily_usage.is_none() {
            return UsageSnapshot::error(v, errors.join("；"));
        }

        let used_cache = used_credits_cache || used_key_cache || used_activity_cache;
        let last_updated = if used_cache {
            cached
                .as_ref()
                .map(|snapshot| snapshot.last_updated)
                .unwrap_or_else(|| chrono::Utc::now().timestamp())
        } else {
            chrono::Utc::now().timestamp()
        };

        UsageSnapshot {
            vendor: v,
            label: v.label().into(),
            brand_color: v.brand_color().into(),
            metrics,
            last_updated,
            status: if errors.is_empty() {
                Status::Ok
            } else {
                Status::Stale
            },
            error: if errors.is_empty() {
                None
            } else {
                Some(errors.join("；"))
            },
            daily_usage,
            model_usage: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge_metric_section;
    use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};

    fn metric(key: &str) -> Metric {
        Metric {
            key: key.into(),
            display_name: key.into(),
            kind: MetricKind::Amount {
                used: 1.0,
                limit: 0.0,
                unit: "$".into(),
            },
            resets_at: None,
            trend: Vec::new(),
            category: None,
        }
    }

    #[test]
    fn failed_section_reuses_only_its_cached_metrics() {
        let cached = UsageSnapshot {
            vendor: Vendor::Openrouter,
            label: "OpenRouter".into(),
            brand_color: "#8B5CF6".into(),
            metrics: vec![metric("total"), metric("total_cost"), metric("limit")],
            last_updated: 1_700_000_000,
            status: Status::Ok,
            error: None,
            daily_usage: None,
            model_usage: None,
        };
        let mut errors = Vec::new();

        let (metrics, used_cache) = merge_metric_section(
            Err("TLS EOF".into()),
            Some(&cached),
            &["total_cost", "limit"],
            "key",
            &mut errors,
        );

        assert!(used_cache);
        assert_eq!(
            metrics.iter().map(|metric| metric.key.as_str()).collect::<Vec<_>>(),
            vec!["total_cost", "limit"]
        );
        assert_eq!(errors, vec!["/key: TLS EOF"]);
    }

    #[test]
    fn successful_section_does_not_keep_obsolete_cached_metrics() {
        let cached = UsageSnapshot {
            vendor: Vendor::Openrouter,
            label: "OpenRouter".into(),
            brand_color: "#8B5CF6".into(),
            metrics: vec![metric("total_cost"), metric("limit")],
            last_updated: 1_700_000_000,
            status: Status::Ok,
            error: None,
            daily_usage: None,
            model_usage: None,
        };
        let mut errors = Vec::new();

        let (metrics, used_cache) = merge_metric_section(
            Ok(vec![metric("total_cost")]),
            Some(&cached),
            &["total_cost", "limit"],
            "key",
            &mut errors,
        );

        assert!(!used_cache);
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].key, "total_cost");
        assert!(errors.is_empty());
    }
}
