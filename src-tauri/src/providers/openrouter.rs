use async_trait::async_trait;
use std::collections::BTreeMap;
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

        // 并发拉取三个端点；/activity 仅 management key 可访问，普通 key 会 403（graceful 跳过）
        let credits_fut = client
            .get("https://openrouter.ai/api/v1/credits")
            .bearer_auth(&key)
            .send();
        let key_fut = client
            .get("https://openrouter.ai/api/v1/key")
            .bearer_auth(&key)
            .send();
        let activity_fut = client
            .get("https://openrouter.ai/api/v1/activity")
            .bearer_auth(&key)
            .send();

        let (credits_res, key_res, activity_res) = tokio::join!(credits_fut, key_fut, activity_fut);

        let credits = match credits_res {
            Ok(r) => match r.json::<CreditsResp>().await {
                Ok(b) => b.data,
                Err(e) => {
                    log::error!("[{v:?}] /credits 解析失败: {e:?}");
                    None
                }
            },
            Err(e) => {
                log::error!("[{v:?}] /credits 请求失败: {e:?}");
                None
            }
        };
        let keydata = match key_res {
            Ok(r) => match r.json::<KeyResp>().await {
                Ok(b) => b.data,
                Err(e) => {
                    log::error!("[{v:?}] /key 解析失败: {e:?}");
                    None
                }
            },
            Err(e) => {
                log::error!("[{v:?}] /key 请求失败: {e:?}");
                None
            }
        };

        // /activity：仅 management key 可访问；403/其它失败时静默跳过（不影响余额/消耗卡片）
        let daily_usage = match activity_res {
            Ok(r) => {
                let status = r.status();
                if status.as_u16() == 403 {
                    log::info!("[{v:?}] /activity 返回 403：需 management key 才能获取每日明细");
                    None
                } else if !status.is_success() {
                    log::warn!("[{v:?}] /activity HTTP {status}，跳过每日明细");
                    None
                } else {
                    match r.json::<ActivityResp>().await {
                        Ok(body) => {
                            let du = build_daily_usage(&body.data);
                            if du.is_empty() {
                                log::info!("[{v:?}] /activity 近 30 天无每日数据");
                            }
                            if du.is_empty() { None } else { Some(du) }
                        }
                        Err(e) => {
                            log::error!("[{v:?}] /activity 解析失败: {e:?}");
                            None
                        }
                    }
                }
            }
            Err(e) => {
                log::error!("[{v:?}] /activity 请求失败: {e:?}");
                None
            }
        };

        if credits.is_none() && keydata.is_none() {
            return UsageSnapshot::error(v, "无法获取用量数据（请求 / 解析均失败，见 app.log）");
        }

        let mut metrics = vec![];

        // 账户余额 = 充值总额 - 累计消耗（来自 /credits），单位美元
        // key 对齐 DeepSeek 的 "total"，便于前端复用余额/消耗双卡片布局
        if let Some(c) = credits {
            let remaining = (c.total_credits - c.total_usage).max(0.0);
            cache::append_history(&v, "total", remaining);
            let trend = cache::read_history(&v, "total", 24);
            metrics.push(Metric {
                key: "total".into(),
                display_name: "账户余额".into(),
                kind: MetricKind::Balance {
                    amount: remaining,
                    currency: "USD".into(),
                },
                resets_at: None,
                category: None,
                trend,
            });
        }

        // 本月消耗（来自 /key 的 usage_monthly），单位美元
        // key 对齐 DeepSeek 的 "total_cost"，前端双卡片布局复用
        if let Some(k) = keydata {
            // usage_monthly 可能为 null（API 有时返回 null 而非 0），此时仍展示卡片（显示 $0.00 或实际值）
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
                    let used_pct = ((limit - remaining) / limit * 100.0).clamp(0.0, 100.0);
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
        }

        UsageSnapshot {
            vendor: v,
            label: v.label().into(),
            brand_color: v.brand_color().into(),
            metrics,
            last_updated: chrono::Utc::now().timestamp(),
            status: Status::Ok,
            error: None,
            daily_usage,
            model_usage: None,
        }
    }
}
