use async_trait::async_trait;
use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

/// GitHub Copilot 用量查询
/// GET https://api.github.com/user/copilot
/// Authorization: Bearer <token>（GitHub Personal Access Token with copilot 权限）
///
/// 响应包含: { "total_allowed": ..., "total_used": ..., "plane": "free|pro|busines" }
pub struct CopilotProvider;

#[derive(serde::Deserialize)]
struct CopilotResp {
    #[serde(default)]
    total_allowed: f64,
    #[serde(default)]
    total_used: f64,
    #[serde(default)]
    plane: Option<String>,
    #[serde(default)]
    usage_as_of_time: Option<i64>,
    // GitHub Copilot Enterprise 字段
    #[serde(default, rename = "seat_breakdown")]
    seat_breakdown: Option<SeatBreakdown>,
    #[serde(default)]
    errors: Option<Vec<CopilotError>>,
}
#[derive(serde::Deserialize)]
struct SeatBreakdown {
    #[serde(default)]
    total: Option<i32>,
    #[serde(default)]
    active: Option<i32>,
    #[serde(default)]
    pending: Option<i32>,
    #[serde(default)]
    pending_invitations: Option<i32>,
}
#[derive(serde::Deserialize, Debug)]
struct CopilotError {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

#[async_trait]
impl Provider for CopilotProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Copilot
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Copilot;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        let client = proxy::build_client();

        let res = client
            .get("https://api.github.com/user/copilot")
            .header("Accept", "application/vnd.github+json")
            .bearer_auth(&key)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await;

        match res {
            Ok(r) => {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                log::info!("[Copilot] API 原始响应: {}", &text);

                if status.as_u16() == 404 {
                    return UsageSnapshot::error(
                        v,
                        "未找到 Copilot 订阅，请确认该账户已激活 GitHub Copilot".to_string(),
                    );
                }
                if status.as_u16() == 403 {
                    return UsageSnapshot::error(
                        v,
                        "Token 权限不足，需要 copilot 权限的 Personal Access Token".to_string(),
                    );
                }
                if !status.is_success() {
                    return UsageSnapshot::error(v, format!("HTTP {status}: {text}"));
                }

                match serde_json::from_str::<CopilotResp>(&text) {
                    Ok(body) => {
                        // 如果有 errors 字段，记录警告但不阻断
                        if let Some(errors) = &body.errors {
                            log::warn!("[Copilot] API 返回错误: {:?}", errors);
                        }

                        let mut metrics = vec![];

                        // 主要指标：总用量百分比
                        if body.total_allowed > 0.0 {
                            let used_pct =
                                (body.total_used / body.total_allowed * 100.0).clamp(0.0, 100.0);
                            let key_name = "copilot_usage".to_string();
                            cache::append_history(&v, &key_name, used_pct);
                            let trend = cache::read_history(&v, &key_name, 24);
                            metrics.push(Metric {
                                key: key_name,
                                display_name: "Copilot 用量".to_string(),
                                kind: MetricKind::Percentage { used_pct },
                                resets_at: None,
                                category: None,
                                                trend,
                                                  });
                            // 同时记录已用数量
                            let amount_key = "copilot_used".to_string();
                            cache::append_history(&v, &amount_key, body.total_used);
                            let amount_trend = cache::read_history(&v, &amount_key, 24);
                            metrics.push(Metric {
                                key: amount_key,
                                display_name: "已用请求数".to_string(),
                                kind: MetricKind::Amount {
                                    used: body.total_used,
                                    limit: body.total_allowed,
                                    unit: "请求".to_string(),
                                },
                                resets_at: None,
                                trend: amount_trend,
                                category: None,
                            });
                        }

                        if metrics.is_empty() {
                            return UsageSnapshot::error(
                                v,
                                "未能解析 Copilot 用量数据，可能未激活 Copilot 订阅".to_string(),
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
                log::error!("[{v:?}] /user/copilot 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}