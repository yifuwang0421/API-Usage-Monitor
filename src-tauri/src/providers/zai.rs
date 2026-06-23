use async_trait::async_trait;
use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

/// Z.AI (GLM) 用量查询（逆向端点，实验性，结构可能随版本变化）
/// GET https://api.z.ai/api/monitor/usage/quota/limit
/// Authorization: Bearer <api_key>
/// 已知响应字段（宽松解析）：会话窗口 / 周窗口用量百分比与重置时间。
/// 不同套餐返回结构略有差异，这里对多种键名做兼容。
pub struct ZaiProvider;

#[derive(serde::Deserialize)]
#[allow(dead_code)]
struct QuotaResp {
    // 成功标志：可能是 {"success": true, "data": {...}} 或直接平铺
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    data: Option<serde_json::Value>,
    #[serde(default)]
    msg: Option<String>,
    // 平铺字段（部分版本）
    #[serde(default)]
    five_hour: Option<Window>,
    #[serde(default)]
    seven_day: Option<Window>,
    #[serde(default)]
    session: Option<Window>,
    #[serde(default)]
    weekly: Option<Window>,
}

#[derive(serde::Deserialize, Default, Clone)]
struct Window {
    #[serde(default)]
    utilization: Option<f64>,
    #[serde(default)]
    used_pct: Option<f64>,
    #[serde(default)]
    resets_at: Option<serde_json::Value>,
}

impl Window {
    fn pct(&self) -> Option<f64> {
        self.utilization.or(self.used_pct)
    }
    fn reset_ts(&self) -> Option<i64> {
        self.resets_at.as_ref().and_then(|v| {
            v.as_i64().or_else(|| {
                v.as_str()
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.timestamp())
            })
        })
    }
}

fn extract_windows(data: &serde_json::Value) -> (Option<Window>, Option<Window>) {
    // 尝试多种键名组合
    let session = data
        .get("five_hour")
        .or_else(|| data.get("session"))
        .and_then(|v| serde_json::from_value::<Window>(v.clone()).ok());
    let weekly = data
        .get("seven_day")
        .or_else(|| data.get("weekly"))
        .and_then(|v| serde_json::from_value::<Window>(v.clone()).ok());
    (session, weekly)
}

#[async_trait]
impl Provider for ZaiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Zai
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Zai;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        let client = proxy::build_client();

        let res = client
            .get("https://api.z.ai/api/monitor/usage/quota/limit")
            .bearer_auth(&key)
            .send()
            .await;

        match res {
            Ok(r) => {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                if !status.is_success() {
                    return UsageSnapshot::error(v, format!("HTTP {status}"));
                }
                match serde_json::from_str::<QuotaResp>(&text) {
                    Ok(body) => {
                        // 优先从 data 提取，再回退平铺字段
                        let (s, w) = if let Some(data) = &body.data {
                            extract_windows(data)
                        } else {
                            (body.five_hour.clone(), body.seven_day.clone())
                        };

                        let mut metrics = vec![];

                        if let Some(session) = &s {
                            if let Some(pct) = session.pct() {
                                cache::append_history(&v, "session", pct);
                                let trend = cache::read_history(&v, "session", 24);
                                metrics.push(Metric {
                                    key: "session".into(),
                                    display_name: "5小时会话".into(),
                                    kind: MetricKind::Percentage {
                                        used_pct: pct.clamp(0.0, 100.0),
                                    },
                                    resets_at: session.reset_ts(),
                                    category: None,
                                    trend,
                                });
                            }
                        }
                        if let Some(weekly) = &w {
                            if let Some(pct) = weekly.pct() {
                                cache::append_history(&v, "weekly", pct);
                                let trend = cache::read_history(&v, "weekly", 24);
                                metrics.push(Metric {
                                    key: "weekly".into(),
                                    display_name: "周用量".into(),
                                    kind: MetricKind::Percentage {
                                        used_pct: pct.clamp(0.0, 100.0),
                                    },
                                    resets_at: weekly.reset_ts(),
                                    category: None,
                                    trend,
                                });
                            }
                        }

                        if metrics.is_empty() {
                            return UsageSnapshot::error(
                                v,
                                body.msg.unwrap_or_else(|| {
                                    "未能解析用量数据（端点结构可能已变更）".into()
                                }),
                            );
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
                log::error!("[{v:?}] /quota/limit 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}
