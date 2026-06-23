use async_trait::async_trait;
use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;

/// Anthropic Claude 用量查询（通过 Claude Code CLI 的 OAuth 登录态）
/// 1. 读取 ~/.claude/.credentials.json 中的 accessToken / refreshToken / expiresAt
/// 2. GET https://api.anthropic.com/api/oauth/usage
///    Authorization: Bearer <accessToken>
///    anthropic-beta: oauth-2025-04-20
/// 3. 若 token 过期，POST https://console.anthropic.com/v1/oauth/token 刷新
///    并回写 credentials.json（保留未知字段）
/// 响应含 five_hour / seven_day 的 utilization（0-1 或 0-100）与 resets_at。
pub struct AnthropicProvider;

fn claude_creds_path() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude").join(".credentials.json"))
}

pub fn oauth_file_exists() -> bool {
    // 不能只看文件是否存在：.credentials.json 可能只含 MCP OAuth 凭据，
    // 而没有 Claude Code CLI 的登录态（claudeAiOauth / 顶层 access_token）。
    // 必须确认能真正读到可用的 access_token，否则设置页会误报“已检测到登录态”。
    read_creds()
        .and_then(|c| c.access_token())
        .map(|t| !t.is_empty())
        .unwrap_or(false)
}

/// credentials.json 的宽松结构：我们只关心认证字段，其余原样保留
#[derive(serde::Deserialize, serde::Serialize, Clone, Default)]
#[allow(non_snake_case)]
struct Credentials {
    #[serde(default)]
    claudeAiOauth: Option<OAuthBlock>,
    // 兜底：部分版本字段可能平铺
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_at: Option<i64>,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Default)]
#[allow(non_snake_case)]
struct OAuthBlock {
    #[serde(default)]
    accessToken: Option<String>,
    #[serde(default)]
    refreshToken: Option<String>,
    #[serde(default)]
    expiresAt: Option<i64>,
    // 保留其它未知字段（scope、account 等）
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Credentials {
    fn access_token(&self) -> Option<String> {
        self.claudeAiOauth
            .as_ref()
            .and_then(|o| o.accessToken.clone())
            .or_else(|| self.access_token.clone())
    }
    fn refresh_token(&self) -> Option<String> {
        self.claudeAiOauth
            .as_ref()
            .and_then(|o| o.refreshToken.clone())
            .or_else(|| self.refresh_token.clone())
    }
    fn expires_at(&self) -> Option<i64> {
        self.claudeAiOauth
            .as_ref()
            .and_then(|o| o.expiresAt)
            .or(self.expires_at)
    }
}

fn read_creds() -> Option<Credentials> {
    let path = claude_creds_path()?;
    let s = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&s).ok()
}

/// 回写 credentials 文件（保留结构，仅更新 token 字段）
fn write_creds(updated: &Credentials) {
    let Some(path) = claude_creds_path() else {
        return;
    };
    // 读取原始 JSON 以保留未知顶层字段
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(obj) = val.as_object_mut() {
                if let Some(oauth) = updated.claudeAiOauth.as_ref() {
                    let mut block = serde_json::Map::new();
                    if let Some(t) = &oauth.accessToken {
                        block.insert("accessToken".into(), t.clone().into());
                    }
                    if let Some(t) = &oauth.refreshToken {
                        block.insert("refreshToken".into(), t.clone().into());
                    }
                    if let Some(t) = oauth.expiresAt {
                        block.insert("expiresAt".into(), t.into());
                    }
                    // 合并回原有 extra 字段
                    for (k, v) in &oauth.extra {
                        block.insert(k.clone(), v.clone());
                    }
                    obj.insert("claudeAiOauth".into(), serde_json::Value::Object(block));
                }
            }
            let _ = std::fs::write(path, serde_json::to_string_pretty(&val).unwrap_or(raw));
        }
    }
}

/// 刷新 token
async fn refresh_token(refresh: &str) -> Result<(String, String, i64), String> {
    let client = reqwest::Client::builder()
        .user_agent("LLMUsageMonitor/0.1")
        .build()
        .map_err(|e| e.to_string())?;

    let res = client
        .post("https://console.anthropic.com/v1/oauth/token")
        .json(&serde_json::json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh,
            "client_id": "9d1c250a-e61b-44d4-91ed-f746f1c9a987"
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?;

    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("刷新失败 HTTP {status}: {text}"));
    }
    #[derive(serde::Deserialize)]
    struct R {
        access_token: String,
        refresh_token: Option<String>,
        expires_in: Option<i64>,
    }
    let r: R = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let new_refresh = r.refresh_token.unwrap_or_else(|| refresh.to_string());
    let expires_at = chrono::Utc::now().timestamp() + r.expires_in.unwrap_or(3600);
    Ok((r.access_token, new_refresh, expires_at))
}

/// 获取有效 access token，必要时刷新
async fn ensure_valid_token() -> Result<String, String> {
    let mut creds = read_creds().ok_or_else(|| "未检测到 Claude 登录态".to_string())?;
    let now = chrono::Utc::now().timestamp();

    // 提前 60s 判定过期
    let expired = creds
        .expires_at()
        .map(|exp| now >= exp - 60)
        .unwrap_or(true);

    if expired {
        let refresh = creds
            .refresh_token()
            .ok_or_else(|| "无 refresh_token，请重新登录 Claude Code".to_string())?;
        let (access, new_refresh, expires_at) = refresh_token(&refresh).await?;

        // 更新 creds 结构并回写
        let mut block = creds
            .claudeAiOauth
            .clone()
            .unwrap_or_default();
        block.accessToken = Some(access.clone());
        block.refreshToken = Some(new_refresh);
        block.expiresAt = Some(expires_at);
        creds.claudeAiOauth = Some(block);
        write_creds(&creds);
        Ok(access)
    } else {
        creds
            .access_token()
            .ok_or_else(|| "无 access_token".to_string())
    }
}

#[derive(serde::Deserialize)]
struct UsageResp {
    #[serde(default)]
    five_hour: Option<Window>,
    #[serde(default)]
    seven_day: Option<Window>,
    #[serde(default)]
    data: Option<serde_json::Value>,
}
#[derive(serde::Deserialize, Default, Clone)]
struct Window {
    #[serde(default)]
    utilization: Option<f64>,
    #[serde(default)]
    resets_at: Option<serde_json::Value>,
}
impl Window {
    fn pct(&self) -> Option<f64> {
        // utilization 可能是 0-1 小数，也可能是 0-100
        self.utilization.map(|u| if u <= 1.0 { u * 100.0 } else { u })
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

fn window_from_value(v: &serde_json::Value) -> Option<Window> {
    serde_json::from_value::<Window>(v.clone()).ok()
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Anthropic
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Anthropic;
        let token = match ensure_valid_token().await {
            Ok(t) => t,
            Err(e) => return UsageSnapshot::error(v, e),
        };

        let client = proxy::build_client();

        let res = client
            .get("https://api.anthropic.com/api/oauth/usage")
            .bearer_auth(&token)
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("Accept", "application/json")
            .send()
            .await;

        match res {
            Ok(r) => {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                if !status.is_success() {
                    return UsageSnapshot::error(v, format!("HTTP {status}"));
                }
                match serde_json::from_str::<UsageResp>(&text) {
                    Ok(body) => {
                        let (s, w) = if let Some(data) = &body.data {
                            (
                                data.get("five_hour").and_then(window_from_value),
                                data.get("seven_day").and_then(window_from_value),
                            )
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
                                    display_name: "7天用量".into(),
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
                            return UsageSnapshot::error(v, "未能解析用量数据");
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
                log::error!("[{v:?}] /oauth/usage 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}
