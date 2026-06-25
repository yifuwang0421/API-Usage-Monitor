use async_trait::async_trait;
use crate::cache;
use crate::config::load_config;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

/// MiniMax coding 套餐用量
/// GET {base}/v1/api/openplatform/coding_plan/remains
/// Authorization: Bearer <key>
/// 响应: { "model_remains": [
///   { "model_name": "abab6.5s-chat",
///     "current_interval_total_count": 1000000, "current_interval_usage_count": 234000,
///     "current_weekly_total_count": 5000000, "current_weekly_usage_count": 1200000,
///     "current_interval_remaining_percent": 97, "current_weekly_remaining_percent": 82,
///     "end_time": 1782025200000, "weekly_end_time": 1782057600000 } ] }  // 毫秒时间戳，窗口结束=重置时间
pub struct MiniMaxProvider;

#[derive(serde::Deserialize)]
struct RemainsResp {
    #[serde(default)]
    model_remains: Vec<ModelRemain>,
    #[serde(default)]
    base_resp: Option<BaseResp>,
}
#[derive(serde::Deserialize)]
struct ModelRemain {
    /// 模型名（保留用于反序列化/调试，当前取首个模型展示）
    #[serde(default)]
    #[allow(dead_code)]
    model_name: String,
    #[serde(default)]
    current_interval_total_count: f64,
    #[serde(default)]
    current_interval_usage_count: f64,
    #[serde(default)]
    current_weekly_total_count: f64,
    #[serde(default)]
    current_weekly_usage_count: f64,
    /// 区间剩余百分比（0-100），API 原生字段优先使用
    #[serde(default)]
    current_interval_remaining_percent: Option<f64>,
    /// 周剩余百分比（0-100），API 原生字段优先使用
    #[serde(default)]
    current_weekly_remaining_percent: Option<f64>,
    // 窗口结束时间（重置时间）：end_time / weekly_end_time，毫秒时间戳
    #[serde(default)]
    end_time: serde_json::Value,
    #[serde(default)]
    weekly_end_time: serde_json::Value,
}
#[derive(serde::Deserialize)]
struct BaseResp {
    #[serde(default)]
    status_msg: String,
}

fn parse_ts(v: &serde_json::Value) -> Option<i64> {
    match v {
        // 字符串：尝试 RFC3339
        serde_json::Value::String(s) if !s.is_empty() => {
            chrono::DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|d| d.timestamp())
        }
        // 整数：毫秒时间戳（13 位）除以 1000，秒时间戳（10 位）直接用
        serde_json::Value::Number(n) => {
            let raw = n.as_i64()?;
            if raw > 1_000_000_000_000 {
                Some(raw / 1000)
            } else {
                Some(raw)
            }
        }
        _ => None,
    }
}

fn usage_pct(remaining_pct: Option<f64>, used: f64, total: f64) -> Option<f64> {
    if let Some(remaining) = remaining_pct {
        return Some((100.0 - remaining).clamp(0.0, 100.0));
    }
    if total > 0.0 {
        return Some((used / total * 100.0).clamp(0.0, 100.0));
    }
    None
}

#[async_trait]
impl Provider for MiniMaxProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Minimax
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Minimax;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        // 读取域名配置
        let cfg = load_config();
        let region = cfg
            .vendors
            .get(&v)
            .and_then(|c| c.minimax_region.clone())
            .unwrap_or_else(|| "cn".into());
        let base = if region == "global" {
            "https://www.minimax.io"
        } else {
            "https://www.minimaxi.com"
        };
        let url = format!("{base}/v1/api/openplatform/coding_plan/remains");

        let client = proxy::build_client();

        let res = client.get(&url).bearer_auth(&key).send().await;

        match res {
            Ok(r) => {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                log::info!("[Minimax] API 原始响应: {}", &text);
                if !status.is_success() {
                    return UsageSnapshot::error(v, format!("HTTP {status}: {text}"));
                }
                match serde_json::from_str::<RemainsResp>(&text) {
                    Ok(body) => {
                        if body.model_remains.is_empty() {
                            let msg = body
                                .base_resp
                                .map(|b| b.status_msg)
                                .unwrap_or_else(|| "无 coding 套餐数据".into());
                            log::warn!("[Minimax] model_remains 为空，完整响应: {}", &text);
                            return UsageSnapshot::error(v, msg);
                        }

                        let mut metrics = vec![];
                        // 取第一个有效模型的区间/周用量，产出与 OpenAI 一致的
                        // session(5h) / weekly 两个 Percentage 指标，前端共用双圆环布局。
                        for m in &body.model_remains {
                            // remaining_percent 存在时始终优先使用；Some(0) 表示额度已耗尽。
                            let Some(interval_pct) = usage_pct(
                                m.current_interval_remaining_percent,
                                m.current_interval_usage_count,
                                m.current_interval_total_count,
                            ) else {
                                continue;
                            };
                            cache::append_history(&v, "session", interval_pct);
                            let trend = cache::read_history(&v, "session", 24);
                            metrics.push(Metric {
                                key: "session".into(),
                                display_name: "5h 限额".into(),
                                kind: MetricKind::Percentage { used_pct: interval_pct },
                                resets_at: parse_ts(&m.end_time),
                                category: None,
                                trend,
                            });
                            // 周用量：同样优先用 remaining_percent
                            let Some(weekly_pct) = usage_pct(
                                m.current_weekly_remaining_percent,
                                m.current_weekly_usage_count,
                                m.current_weekly_total_count,
                            ) else {
                                continue;
                            };
                            cache::append_history(&v, "weekly", weekly_pct);
                            let trend = cache::read_history(&v, "weekly", 24);
                            metrics.push(Metric {
                                key: "weekly".into(),
                                display_name: "周限额".into(),
                                kind: MetricKind::Percentage { used_pct: weekly_pct },
                                resets_at: parse_ts(&m.weekly_end_time),
                                category: None,
                                trend,
                            });
                            // 只取第一个有效模型，避免多模型重复
                            break;
                        }

                        UsageSnapshot {
                            vendor: v,
                            label: v.label().into(),
                            brand_color: v.brand_color().into(),
                            metrics,
                            last_updated: chrono::Utc::now().timestamp(),
                            status: Status::Ok,
                            error: None,
                            daily_usage: None,
                            model_usage: None,
                        }
                    }
                    Err(e) => UsageSnapshot::error(v, format!("解析失败: {e}")),
                }
            }
            Err(e) => {
                log::error!("[{v:?}] /coding_plan/remains 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{usage_pct, ModelRemain};

    #[test]
    fn zero_remaining_means_fully_used() {
        assert_eq!(usage_pct(Some(0.0), 0.0, 0.0), Some(100.0));
    }

    #[test]
    fn full_remaining_means_unused() {
        assert_eq!(usage_pct(Some(100.0), 50.0, 100.0), Some(0.0));
    }

    #[test]
    fn missing_remaining_falls_back_to_counts() {
        assert_eq!(usage_pct(None, 25.0, 100.0), Some(25.0));
    }

    #[test]
    fn missing_remaining_and_total_has_no_metric() {
        assert_eq!(usage_pct(None, 0.0, 0.0), None);
    }

    #[test]
    fn deserialization_distinguishes_zero_from_missing() {
        let with_zero: ModelRemain = serde_json::from_value(serde_json::json!({
            "current_interval_remaining_percent": 0
        }))
        .unwrap();
        let missing: ModelRemain = serde_json::from_value(serde_json::json!({})).unwrap();

        assert_eq!(with_zero.current_interval_remaining_percent, Some(0.0));
        assert_eq!(missing.current_interval_remaining_percent, None);
    }
}
