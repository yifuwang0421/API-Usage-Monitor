use async_trait::async_trait;
use serde::Deserialize;
use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;

/// Handles fields that API sometimes sends as a number (0) and sometimes as a
/// string ("0").  Without this, serde returns "invalid type: string "0", expected
/// f64".
fn f64_or_string<'de, D>(deser: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        F64(f64),
        String(String),
    }
    let raw = Option::<Raw>::deserialize(deser)?;
    Ok(raw.map(|r| match r {
        Raw::F64(v) => v,
        Raw::String(s) => s.parse().unwrap_or(0.0),
    }))
}


/// OpenAI Codex 用量查询（通过 Codex CLI 的 OAuth 登录态）
/// 1. 读取 ~/.codex/auth.json 中的 access_token
/// 2. GET https://chatgpt.com/backend-api/wham/usage
///    Authorization: Bearer <access_token>
/// 已知响应（宽松解析）：含 5h / weekly 百分比与重置时间，以及 credits。
pub struct OpenAiProvider;

/// ~/.codex/auth.json 路径
fn codex_auth_path() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|h| h.join(".codex").join("auth.json"))
}

#[derive(serde::Deserialize)]
struct AuthFile {
    // 字段名可能是 access_token / tokens.access_token / OPENAI_API_KEY 等
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    tokens: Option<Tokens>,
}
#[derive(serde::Deserialize)]
struct Tokens {
    #[serde(default)]
    access_token: Option<String>,
}

fn read_codex_token() -> Option<String> {
    let path = codex_auth_path()?;
    let s = std::fs::read_to_string(path).ok()?;
    let auth: AuthFile = serde_json::from_str(&s).ok()?;
    auth.access_token.or(auth.tokens.and_then(|t| t.access_token))
}

pub fn oauth_file_exists() -> bool {
    // 校验 auth.json 不仅是文件存在，还要能读到非空 access_token，
    // 避免设置页误报“已检测到登录态”。
    read_codex_token()
        .map(|t| !t.is_empty())
        .unwrap_or(false)
}

#[derive(serde::Deserialize)]
struct UsageResp {
    // 新版响应：用量在 rate_limit.primary_window (5h) / secondary_window (周) 下
    #[serde(default)]
    rate_limit: Option<RateLimit>,
    // 旧版兼容：顶层 five_hour / weekly / seven_day
    #[serde(default)]
    five_hour: Option<Window>,
    #[serde(default)]
    weekly: Option<Window>,
    #[serde(default)]
    seven_day: Option<Window>,
    #[serde(default)]
    credits: Option<Credits>,
    #[serde(default)]
    data: Option<serde_json::Value>,
}

/// 新版响应中的 rate_limit 容器
#[derive(serde::Deserialize, Default)]
struct RateLimit {
    #[serde(default)]
    primary_window: Option<PrimaryWindow>,
    #[serde(default)]
    secondary_window: Option<PrimaryWindow>,
}

/// 新版窗口结构：used_percent + reset_at(unix 秒) + limit_window_seconds
#[derive(serde::Deserialize, Default, Clone)]
struct PrimaryWindow {
    #[serde(default, deserialize_with = "f64_or_string")]
    used_percent: Option<f64>,
    /// 窗口时长（秒）：18000 = 5h，604800 = 7天
    #[serde(default, deserialize_with = "f64_or_string")]
    limit_window_seconds: Option<f64>,
    /// 重置时间戳（unix 秒）
    #[serde(default, deserialize_with = "f64_or_string")]
    reset_at: Option<f64>,
}

impl PrimaryWindow {
    fn pct(&self) -> Option<f64> {
        self.used_percent
    }
    fn reset_ts(&self) -> Option<i64> {
        self.reset_at.map(|v| v as i64)
    }
    fn window_secs(&self) -> Option<f64> {
        self.limit_window_seconds
    }
}

/// 旧版窗口结构（utilization/used_pct/percentage + resets_at）
#[derive(serde::Deserialize, Default, Clone)]
struct Window {
    #[serde(default, deserialize_with = "f64_or_string")]
    utilization: Option<f64>,
    #[serde(default, deserialize_with = "f64_or_string")]
    used_pct: Option<f64>,
    #[serde(default, deserialize_with = "f64_or_string")]
    percentage: Option<f64>,
    #[serde(default)]
    resets_at: Option<serde_json::Value>,
}
impl Window {
    fn pct(&self) -> Option<f64> {
        self.utilization
            .or(self.used_pct)
            .or(self.percentage)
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
#[derive(serde::Deserialize)]
struct Credits {
    #[serde(default, deserialize_with = "f64_or_string")]
    balance: Option<f64>,
    #[serde(default, deserialize_with = "f64_or_string")]
    remaining: Option<f64>,
}

fn window_from_value(v: &serde_json::Value) -> Option<Window> {
    serde_json::from_value::<Window>(v.clone()).ok()
}

/// 旧版兼容：从顶层字段或 data.<key> 中取一个 Window（owned）
fn legacy_window(top: Option<&Window>, data: &Option<serde_json::Value>, keys: &[&str]) -> Option<Window> {
    if let Some(w) = top {
        return Some(w.clone());
    }
    if let Some(d) = data {
        for k in keys {
            if let Some(v) = d.get(k) {
                if let Some(w) = window_from_value(v) {
                    return Some(w);
                }
            }
        }
    }
    None
}

/// 解析窗口得到的归一化结果
struct ParsedWindow {
    pct: f64,
    reset_ts: Option<i64>,
    /// 窗口时长（秒）：18000=5h，604800=7天。保留供后续扩展展示。
    #[allow(dead_code)]
    window_secs: Option<f64>,
}

/// 5h（primary）窗口：优先用新版 rate_limit.primary_window，回退到旧版 five_hour
fn parse_session_window(body: &UsageResp) -> Option<ParsedWindow> {
    if let Some(pw) = body.rate_limit.as_ref().and_then(|r| r.primary_window.as_ref()) {
        if let Some(pct) = pw.pct() {
            return Some(ParsedWindow {
                pct,
                reset_ts: pw.reset_ts(),
                window_secs: pw.window_secs(),
            });
        }
    }
    // 旧版：顶层 five_hour 或 data.five_hour
    let win = legacy_window(body.five_hour.as_ref(), &body.data, &["five_hour"]);
    if let Some(w) = win {
        if let Some(pct) = w.pct() {
            return Some(ParsedWindow {
                pct,
                reset_ts: w.reset_ts(),
                window_secs: None,
            });
        }
    }
    None
}

/// 周（secondary）窗口：优先用新版 rate_limit.secondary_window，回退到旧版 seven_day/weekly
fn parse_weekly_window(body: &UsageResp) -> Option<ParsedWindow> {
    if let Some(pw) = body
        .rate_limit
        .as_ref()
        .and_then(|r| r.secondary_window.as_ref())
    {
        if let Some(pct) = pw.pct() {
            return Some(ParsedWindow {
                pct,
                reset_ts: pw.reset_ts(),
                window_secs: pw.window_secs(),
            });
        }
    }
    // 旧版：顶层 seven_day/weekly 或 data.seven_day/weekly
    let top = body.seven_day.as_ref().or(body.weekly.as_ref());
    let win = legacy_window(top, &body.data, &["seven_day", "weekly"]);
    if let Some(w) = win {
        if let Some(pct) = w.pct() {
            return Some(ParsedWindow {
                pct,
                reset_ts: w.reset_ts(),
                window_secs: None,
            });
        }
    }
    None
}

#[async_trait]
impl Provider for OpenAiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Openai
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Openai;
        let token = match read_codex_token() {
            Some(t) => t,
            None => {
                return UsageSnapshot::error(
                    v,
                    "未检测到 Codex 登录态，请先运行 codex 登录".to_string(),
                );
            }
        };

        let client = proxy::build_client();

        let res = client
            .get("https://chatgpt.com/backend-api/wham/usage")
            .bearer_auth(&token)
            .header("Accept", "application/json")
            .send()
            .await;

        match res {
            Ok(r) => {
                let status = r.status();
                let text = r.text().await.unwrap_or_default();
                log::info!("[OpenAI] raw response (first 500 chars): {}", &text[..text.len().min(500)]);
                if !status.is_success() {
                    return UsageSnapshot::error(v, format!("HTTP {status}"));
                }
                match serde_json::from_str::<UsageResp>(&text) {
                    Err(e) => {
                        log::error!("[OpenAI] parse error: {e}");
                        log::error!("[OpenAI] response was: {}", &text[..text.len().min(200)]);
                        return UsageSnapshot::error(v, format!("解析失败: {e}"));
                    }
                    Ok(body) => {
                        let s = parse_session_window(&body);
                        let w = parse_weekly_window(&body);

                        let mut metrics = vec![];
                        if let Some(session) = &s {
                            cache::append_history(&v, "session", session.pct);
                            let trend = cache::read_history(&v, "session", 24);
                            metrics.push(Metric {
                                key: "session".into(),
                                display_name: "5h 限额".into(),
                                kind: MetricKind::Percentage {
                                    used_pct: session.pct.clamp(0.0, 100.0),
                                },
                                resets_at: session.reset_ts,
                                category: None,
                                trend,
                            });
                        }
                        if let Some(weekly) = &w {
                            cache::append_history(&v, "weekly", weekly.pct);
                            let trend = cache::read_history(&v, "weekly", 24);
                            metrics.push(Metric {
                                key: "weekly".into(),
                                display_name: "周限额".into(),
                                kind: MetricKind::Percentage {
                                    used_pct: weekly.pct.clamp(0.0, 100.0),
                                },
                                resets_at: weekly.reset_ts,
                                category: None,
                                trend,
                            });
                        }
                        if let Some(c) = &body.credits {
                            if let Some(rem) = c.remaining.or(c.balance) {
                                cache::append_history(&v, "credits", rem);
                                let trend = cache::read_history(&v, "credits", 24);
                                metrics.push(Metric {
                                    key: "credits".into(),
                                    display_name: "credits".into(),
                                    kind: MetricKind::Balance {
                                        amount: rem,
                                        currency: "USD".into(),
                                    },
                                    resets_at: None,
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
                }
            }
            Err(e) => {
                log::error!("[{v:?}] /wham/usage 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}
