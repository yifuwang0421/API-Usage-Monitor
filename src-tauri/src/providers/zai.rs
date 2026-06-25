use async_trait::async_trait;
use serde_json::Value;

use crate::cache;
use crate::config::load_config;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::providers::Provider;
use crate::proxy;
use crate::secrets;

/// 智谱 Coding Plan 配额查询（未公开稳定 API，结构可能随版本变化）。
/// 国内：https://open.bigmodel.cn/api/monitor/usage/quota/limit
/// 海外：https://api.z.ai/api/monitor/usage/quota/limit
/// Authorization 直接传 API Key，不加 Bearer 前缀。
pub struct ZaiProvider;

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
    })
}

fn reset_ts(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if let Some(raw) = value.as_i64() {
        return Some(if raw > 1_000_000_000_000 {
            raw / 1000
        } else {
            raw
        });
    }
    value
        .as_str()
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|date| date.timestamp())
}

fn quota_metric(vendor: &Vendor, key: &str, used_pct: f64, resets_at: Option<i64>) -> Metric {
    let used_pct = used_pct.clamp(0.0, 100.0);
    cache::append_history(vendor, key, used_pct);

    Metric {
        key: key.into(),
        display_name: if key == "session" {
            "5h 限额".into()
        } else {
            "周限额".into()
        },
        kind: MetricKind::Percentage { used_pct },
        resets_at,
        trend: cache::read_history(vendor, key, 24),
        category: None,
    }
}

fn parse_limit_metrics(vendor: &Vendor, data: &Value) -> Vec<Metric> {
    let mut session = None;
    let mut weekly = None;

    if let Some(limits) = data.get("limits").and_then(Value::as_array) {
        for limit in limits {
            if limit.get("type").and_then(Value::as_str) != Some("TOKENS_LIMIT") {
                continue;
            }

            let Some(percentage) = number(limit.get("percentage")) else {
                continue;
            };
            let resets_at = reset_ts(limit.get("nextResetTime"));

            match number(limit.get("unit")).map(|unit| unit as i64) {
                // unit=3, number=5：5 小时窗口。
                Some(3) if session.is_none() => {
                    session = Some(quota_metric(vendor, "session", percentage, resets_at));
                }
                // unit=6, number=1：周窗口。
                Some(6) if weekly.is_none() => {
                    weekly = Some(quota_metric(vendor, "weekly", percentage, resets_at));
                }
                _ => {}
            }
        }
    }

    [session, weekly].into_iter().flatten().collect()
}

fn parse_legacy_window(
    vendor: &Vendor,
    data: &Value,
    key: &str,
    names: &[&str],
) -> Option<Metric> {
    let window = names.iter().find_map(|name| data.get(*name))?;
    let percentage = number(
        window
            .get("utilization")
            .or_else(|| window.get("used_pct"))
            .or_else(|| window.get("percentage")),
    )?;
    let resets_at = reset_ts(
        window
            .get("resets_at")
            .or_else(|| window.get("resetTime"))
            .or_else(|| window.get("nextResetTime")),
    );
    Some(quota_metric(vendor, key, percentage, resets_at))
}

fn parse_metrics(vendor: &Vendor, payload: &Value) -> Vec<Metric> {
    let data = payload.get("data").unwrap_or(payload);
    let metrics = parse_limit_metrics(vendor, data);
    if !metrics.is_empty() {
        return metrics;
    }

    [
        parse_legacy_window(vendor, data, "session", &["five_hour", "session"]),
        parse_legacy_window(vendor, data, "weekly", &["seven_day", "weekly"]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[async_trait]
impl Provider for ZaiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Zai
    }

    async fn fetch(&self) -> UsageSnapshot {
        let vendor = Vendor::Zai;
        let key = match secrets::load_key(vendor) {
            Some(key) => key,
            None => return UsageSnapshot::not_configured(vendor),
        };

        let config = load_config();
        let region = config
            .vendors
            .get(&vendor)
            .and_then(|vendor_config| vendor_config.zai_region.as_deref())
            .unwrap_or("global");
        let base = if region == "cn" {
            "https://open.bigmodel.cn"
        } else {
            "https://api.z.ai"
        };
        let url = format!("{base}/api/monitor/usage/quota/limit");

        let response = proxy::build_client()
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, &key)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await;

        match response {
            Ok(response) => {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                if !status.is_success() {
                    return UsageSnapshot::error(vendor, format!("HTTP {status}"));
                }

                match serde_json::from_str::<Value>(&text) {
                    Ok(payload) => {
                        if payload.get("success").and_then(Value::as_bool) == Some(false) {
                            let message = payload
                                .get("msg")
                                .and_then(Value::as_str)
                                .unwrap_or("额度接口返回失败");
                            return UsageSnapshot::error(vendor, message);
                        }

                        let metrics = parse_metrics(&vendor, &payload);
                        if metrics.is_empty() {
                            return UsageSnapshot::error(
                                vendor,
                                "未能解析智谱 5h / 周配额数据（接口结构可能已变更）",
                            );
                        }

                        UsageSnapshot {
                            vendor,
                            label: vendor.label().into(),
                            brand_color: vendor.brand_color().into(),
                            metrics,
                            last_updated: chrono::Utc::now().timestamp(),
                            status: Status::Ok,
                            error: None,
                            daily_usage: None,
                            model_usage: None,
                        }
                    }
                    Err(error) => UsageSnapshot::error(vendor, format!("解析失败: {error}")),
                }
            }
            Err(error) => {
                log::error!("[{vendor:?}] {url} 请求失败: {error:?}");
                UsageSnapshot::error(vendor, format!("请求失败: {error:?}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_metrics;
    use crate::models::{MetricKind, Vendor};

    #[test]
    fn parses_current_coding_plan_windows() {
        let payload = serde_json::json!({
            "success": true,
            "data": {
                "limits": [
                    {
                        "type": "TOKENS_LIMIT",
                        "unit": 3,
                        "number": 5,
                        "percentage": 12,
                        "nextResetTime": 1_780_539_971_291_i64
                    },
                    {
                        "type": "TOKENS_LIMIT",
                        "unit": 6,
                        "number": 1,
                        "percentage": 32,
                        "nextResetTime": 1_780_742_112_996_i64
                    },
                    {
                        "type": "TIME_LIMIT",
                        "unit": 5,
                        "percentage": 5
                    }
                ]
            }
        });

        let metrics = parse_metrics(&Vendor::Zai, &payload);
        assert_eq!(metrics.len(), 2);
        assert_eq!(metrics[0].key, "session");
        assert_eq!(metrics[1].key, "weekly");
        assert_eq!(metrics[0].resets_at, Some(1_780_539_971));
        assert_eq!(metrics[1].resets_at, Some(1_780_742_112));
        assert!(matches!(
            metrics[0].kind,
            MetricKind::Percentage { used_pct } if used_pct == 12.0
        ));
        assert!(matches!(
            metrics[1].kind,
            MetricKind::Percentage { used_pct } if used_pct == 32.0
        ));
    }
}
