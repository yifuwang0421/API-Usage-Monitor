use async_trait::async_trait;
use serde_json::Value;

use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::providers::Provider;
use crate::proxy;
use crate::secrets;

/// Kimi Coding Plan 配额查询。
/// GET https://api.kimi.com/coding/v1/usages
/// Authorization: Bearer <sk-kimi-...>
pub struct KimiProvider;

fn number(value: Option<&Value>) -> Option<f64> {
    value.and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
    })
}

fn text<'a>(object: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| object.get(*key)?.as_str())
}

fn reset_ts(detail: &Value) -> Option<i64> {
    for key in ["reset_at", "resetAt", "reset_time", "resetTime"] {
        let Some(value) = detail.get(key) else {
            continue;
        };
        if let Some(raw) = value.as_i64() {
            return Some(if raw > 1_000_000_000_000 {
                raw / 1000
            } else {
                raw
            });
        }
        if let Some(raw) = value.as_str() {
            if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) {
                return Some(parsed.timestamp());
            }
        }
    }

    for key in ["reset_in", "resetIn", "ttl"] {
        if let Some(seconds) = number(detail.get(key)) {
            return Some(chrono::Utc::now().timestamp() + seconds.max(0.0) as i64);
        }
    }

    None
}

fn used_pct(detail: &Value) -> Option<f64> {
    let limit = number(detail.get("limit").or_else(|| detail.get("limit_amount")))?;
    if limit <= 0.0 {
        return None;
    }

    let used = number(detail.get("used").or_else(|| detail.get("used_amount")))
        .or_else(|| number(detail.get("remaining")).map(|remaining| limit - remaining))
        .unwrap_or(0.0);

    Some((used / limit * 100.0).clamp(0.0, 100.0))
}

fn window_kind(item: &Value, detail: &Value) -> Option<&'static str> {
    let label = text(item, &["name", "title", "scope"])
        .or_else(|| text(detail, &["name", "title", "scope"]))
        .unwrap_or_default()
        .to_ascii_lowercase();

    if label.contains("weekly") || label.contains("week") || label.contains('周') {
        return Some("weekly");
    }
    if label.contains("5h")
        || label.contains("5 hour")
        || label.contains("5-hour")
        || label.contains("5hr")
        || label.contains("5小时")
    {
        return Some("session");
    }

    let window = item.get("window").unwrap_or(item);
    let duration = number(window.get("duration"))?;
    let unit = text(window, &["timeUnit", "time_unit"])
        .unwrap_or_default()
        .to_ascii_uppercase();

    if (unit.contains("MINUTE") && (duration - 300.0).abs() < f64::EPSILON)
        || (unit.contains("HOUR") && (duration - 5.0).abs() < f64::EPSILON)
    {
        return Some("session");
    }
    if (unit.contains("DAY") && (duration - 7.0).abs() < f64::EPSILON)
        || (unit.contains("HOUR") && (duration - 168.0).abs() < f64::EPSILON)
    {
        return Some("weekly");
    }

    None
}

fn metric(vendor: &Vendor, key: &str, detail: &Value) -> Option<Metric> {
    let pct = used_pct(detail)?;
    cache::append_history(vendor, key, pct);

    Some(Metric {
        key: key.into(),
        display_name: if key == "session" {
            "5h 限额".into()
        } else {
            "周限额".into()
        },
        kind: MetricKind::Percentage { used_pct: pct },
        resets_at: reset_ts(detail),
        trend: cache::read_history(vendor, key, 24),
        category: None,
    })
}

fn parse_metrics(vendor: &Vendor, payload: &Value) -> Vec<Metric> {
    let mut session = None;
    let mut weekly = payload
        .get("usage")
        .and_then(|detail| metric(vendor, "weekly", detail));

    if let Some(limits) = payload.get("limits").and_then(Value::as_array) {
        for item in limits {
            let detail = item.get("detail").unwrap_or(item);
            match window_kind(item, detail) {
                Some("session") if session.is_none() => {
                    session = metric(vendor, "session", detail);
                }
                Some("weekly") if weekly.is_none() => {
                    weekly = metric(vendor, "weekly", detail);
                }
                _ => {}
            }
        }
    }

    let mut metrics = Vec::with_capacity(2);
    if let Some(metric) = session {
        metrics.push(metric);
    }
    if let Some(metric) = weekly {
        metrics.push(metric);
    }
    metrics
}

#[async_trait]
impl Provider for KimiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Kimi
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Kimi;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        let client = proxy::build_client();
        let response = client
            .get("https://api.kimi.com/coding/v1/usages")
            .bearer_auth(&key)
            .header(reqwest::header::USER_AGENT, "KimiCLI/1.6")
            .send()
            .await;

        match response {
            Ok(response) => {
                let status = response.status();
                let text = response.text().await.unwrap_or_default();
                if !status.is_success() {
                    let hint = if status.as_u16() == 401 {
                        "；请使用 Kimi Coding Plan 的 sk-kimi-... 密钥"
                    } else {
                        ""
                    };
                    return UsageSnapshot::error(v, format!("HTTP {status}{hint}"));
                }

                match serde_json::from_str::<Value>(&text) {
                    Ok(payload) => {
                        let metrics = parse_metrics(&v, &payload);
                        if metrics.is_empty() {
                            return UsageSnapshot::error(v, "未能解析 Kimi 5h / 周配额数据");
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
                    Err(error) => UsageSnapshot::error(v, format!("解析失败: {error}")),
                }
            }
            Err(error) => {
                log::error!("[{v:?}] Kimi Coding Plan usages 请求失败: {error:?}");
                UsageSnapshot::error(v, format!("请求失败: {error:?}"))
            }
        }
    }
}
