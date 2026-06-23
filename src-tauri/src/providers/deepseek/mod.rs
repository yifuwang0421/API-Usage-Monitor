// DeepSeek provider module — re-export webview from this directory
#[path = "."]
mod webview_mod {
    pub mod webview;
}

pub use webview_mod::webview::start_usage_sync_async;

use async_trait::async_trait;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;

use crate::cache;
use crate::models::{DailyUsage, Metric, MetricKind, ModelUsageSummary, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

// ──────────────────────────────────────────────────────────────
// API types — 匹配 DeepSeek 平台实际响应格式
// ──────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct BalanceResp {
    #[serde(default)]
    is_available: bool,
    #[serde(default)]
    balance_infos: Vec<BalanceInfo>,
}

#[derive(Deserialize)]
struct BalanceInfo {
    currency: String,
    total_balance: String,
    #[serde(default)]
    granted_balance: String,
    #[serde(default)]
    topped_up_balance: String,
}

// 用量接口的嵌套响应结构：
// { data: { biz_data: { total: [...], days: [...] } } }
#[derive(Deserialize)]
struct UsageAmountResp {
    data: UsageAmountData,
}

#[derive(Deserialize)]
struct UsageAmountData {
    biz_data: UsageAmountBiz,
}

#[derive(Deserialize)]
struct UsageAmountBiz {
    #[serde(default)]
    total: Vec<ModelUsage>,
    #[serde(default)]
    days: Vec<DayUsage>,
}

#[derive(Deserialize)]
struct ModelUsage {
    model: String,
    #[serde(default)]
    usage: Vec<UsageEntry>,
}

#[derive(Deserialize)]
struct DayUsage {
    date: String,
    #[serde(default)]
    data: Vec<ModelUsage>,
}

#[derive(Deserialize)]
struct UsageEntry {
    #[serde(rename = "type")]
    kind: String,
    /// amount 在 API 中是字符串
    amount: String,
}

// 费用接口（结构与 amount 相同，只是 usage 中 type 不同）
// { data: { biz_data: [{ total: [...], days: [...] }] } }
#[derive(Deserialize)]
struct UsageCostResp {
    data: UsageCostData,
}

#[derive(Deserialize)]
struct UsageCostData {
    #[serde(default)]
    biz_data: Vec<UsageCostBiz>,
}

#[derive(Deserialize)]
struct UsageCostBiz {
    #[serde(default)]
    total: Vec<ModelCost>,
    #[serde(default)]
    days: Vec<DayCost>,
}

#[derive(Deserialize)]
struct ModelCost {
    model: String,
    #[serde(default)]
    usage: Vec<CostEntry>,
}

#[derive(Deserialize)]
struct DayCost {
    date: String,
    #[serde(default)]
    data: Vec<ModelCost>,
}

#[derive(Deserialize)]
struct CostEntry {
    #[serde(rename = "type")]
    kind: String,
    /// cost amount 在 API 中是字符串
    amount: String,
}

// ──────────────────────────────────────────────────────────────
// HTTP helpers
// ──────────────────────────────────────────────────────────────

/// 构建用量 API 的请求头（返回 owned HeaderMap，避免闭包生命周期问题）
fn usage_headers(token: &str) -> reqwest::header::HeaderMap {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let mut map = HeaderMap::new();
    map.insert(
        HeaderName::from_static("authorization"),
        HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
    );
    map.insert(
        HeaderName::from_static("x-app-version"),
        HeaderValue::from_static("1.0.0"),
    );
    map.insert(
        reqwest::header::USER_AGENT,
        HeaderValue::from_static(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
        ),
    );
    map
}

async fn fetch_usage_amount(token: &str, month: u32, year: u32) -> Result<UsageAmountResp, String> {
    let url = format!(
        "https://platform.deepseek.com/api/v0/usage/amount?month={}&year={}",
        month, year
    );
    let client = proxy::build_client();
    let resp = client
        .get(&url)
        .headers(usage_headers(token))
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {text}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("解析失败: {e} | body: {text}"))
}

async fn fetch_usage_cost(token: &str, month: u32, year: u32) -> Result<UsageCostResp, String> {
    let url = format!(
        "https://platform.deepseek.com/api/v0/usage/cost?month={}&year={}",
        month, year
    );
    let client = proxy::build_client();
    let resp = client
        .get(&url)
        .headers(usage_headers(token))
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {text}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("解析失败: {e} | body: {text}"))
}

// ──────────────────────────────────────────────────────────────
// Provider implementation
// ──────────────────────────────────────────────────────────────

pub struct DeepSeekProvider;

#[async_trait]
impl Provider for DeepSeekProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Deepseek
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Deepseek;
        let api_key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        // ── 1. 余额 ──────────────────────────────────────────────
        let balance_snap = fetch_balance(&api_key, v).await;
        let (balance_metrics, is_available) = match balance_snap {
            Ok((metrics, available)) => (metrics, available),
            Err(e) => return UsageSnapshot::error(v, e),
        };

        // ── 2. 用量（需要 usage_token）───────────────────────────
        let usage_token = match secrets::load_usage_token() {
            Some(t) => t,
            None => {
                return UsageSnapshot {
                    vendor: v,
                    label: v.label().into(),
                    brand_color: v.brand_color().into(),
                    metrics: balance_metrics,
                    last_updated: chrono::Utc::now().timestamp(),
                    status: if is_available { Status::Ok } else { Status::Error },
                    error: Some("未配置用量 Token（平台登录态），仅显示余额".into()),
                    daily_usage: None,
                    model_usage: None,
                };
            }
        };

        let now = chrono::Utc::now();
        let month = now.format("%m").to_string();
        let year = now.format("%Y").to_string();
        let month_u: u32 = month.parse().unwrap_or(1);
        let year_u: u32 = year.parse().unwrap_or(2026);

        let (amount_this, cost_this) = match fetch_monthly(&usage_token, month_u, year_u).await {
            Ok(pair) => pair,
            Err(e) => {
                let mut snap = UsageSnapshot::error(v, format!("用量获取失败: {e}"));
                snap.metrics = balance_metrics;
                return snap;
            }
        };

        let (month_prev, year_prev) = if month_u == 1 {
            (12, year_u - 1)
        } else {
            (month_u - 1, year_u)
        };
        let (_amount_prev, _cost_prev) = match fetch_monthly(&usage_token, month_prev, year_prev).await {
            Ok(pair) => pair,
            Err(_) => (
                UsageAmountResp {
                    data: UsageAmountData {
                        biz_data: UsageAmountBiz {
                            total: vec![],
                            days: vec![],
                        },
                    },
                },
                UsageCostResp {
                    data: UsageCostData {
                        biz_data: vec![],
                    },
                },
            ),
        };

        let usage_metrics = build_usage_metrics(&amount_this, &cost_this);

        // ── 构建每日明细（供前端柱状图） ──
        let daily_usage = build_daily_usage(&amount_this, &cost_this);
        // ── 构建按模型汇总 ──
        let model_usage = build_model_summary(&amount_this, &cost_this);

        log::info!(
            "[DeepSeek] daily_usage: {} days, model_usage: {} models, cost metrics: {}",
            daily_usage.len(),
            model_usage.len(),
            usage_metrics.len(),
        );
        if daily_usage.is_empty() {
            log::warn!(
                "[DeepSeek] daily_usage is EMPTY! amount.days count={}, cost.days count={}",
                amount_this.data.biz_data.days.len(),
                cost_this.data.biz_data.first().map(|b| b.days.len()).unwrap_or(0),
            );
        }

        let mut all_metrics = balance_metrics;
        all_metrics.extend(usage_metrics);

        UsageSnapshot {
            vendor: v,
            label: v.label().into(),
            brand_color: v.brand_color().into(),
            metrics: all_metrics,
            last_updated: chrono::Utc::now().timestamp(),
            status: if is_available { Status::Ok } else { Status::Error },
            error: if is_available { None } else { Some("账户不可用".into()) },
            daily_usage: Some(daily_usage),
            model_usage: Some(model_usage),
        }
    }
}

async fn fetch_monthly(
    token: &str,
    month: u32,
    year: u32,
) -> Result<(UsageAmountResp, UsageCostResp), String> {
    let (amount, cost) =
        tokio::join!(fetch_usage_amount(token, month, year), fetch_usage_cost(token, month, year),);
    match (amount, cost) {
        (Ok(a), Ok(c)) => Ok((a, c)),
        (Err(e), _) => Err(format!("amount 失败: {e}")),
        (_, Err(e)) => Err(format!("cost 失败: {e}")),
    }
}

async fn fetch_balance(api_key: &str, v: Vendor) -> Result<(Vec<Metric>, bool), String> {
    let client = proxy::build_client();
    let res = client
        .get("https://api.deepseek.com/user/balance")
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|e| format!("请求失败: {e}"))?;

    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("HTTP {status}: {text}"));
    }

    let body: BalanceResp =
        serde_json::from_str(&text).map_err(|e| format!("解析失败: {e} | body: {text}"))?;

    let info = body
        .balance_infos
        .iter()
        .find(|i| i.currency == "USD")
        .or(body.balance_infos.first());

    let mut metrics = vec![];
    if let Some(info) = info {
        let total: f64 = info.total_balance.parse().unwrap_or(0.0);
        let granted: f64 = info.granted_balance.parse().unwrap_or(0.0);
        let topped: f64 = info.topped_up_balance.parse().unwrap_or(0.0);
        let cur = info.currency.clone();

        cache::append_history(&v, "total", total);
        let trend = cache::read_history(&v, "total", 24);

        metrics.push(Metric {
            key: "total".into(),
            display_name: "总余额".into(),
            kind: MetricKind::Balance {
                amount: total,
                currency: cur.clone(),
            },
            resets_at: None,
            trend,
            category: Some("balance".into()),
        });
        metrics.push(Metric {
            key: "granted".into(),
            display_name: "赠送额度".into(),
            kind: MetricKind::Balance {
                amount: granted,
                currency: cur.clone(),
            },
            resets_at: None,
            trend: vec![],
            category: Some("balance".into()),
        });
        metrics.push(Metric {
            key: "topped".into(),
            display_name: "充值额度".into(),
            kind: MetricKind::Balance {
                amount: topped,
                currency: cur,
            },
            resets_at: None,
            trend: vec![],
            category: Some("balance".into()),
        });
    }

    if metrics.is_empty() {
        return Err("无可读余额信息".into());
    }

    Ok((metrics, body.is_available))
}

fn build_usage_metrics(amount: &UsageAmountResp, cost: &UsageCostResp) -> Vec<Metric> {
    let mut metrics = vec![];

    let mut total_requests: f64 = 0.0;
    let mut total_prompt_tokens: f64 = 0.0;
    let mut total_prompt_cache_hit: f64 = 0.0;
    let mut total_response_tokens: f64 = 0.0;
    let mut total_cost: f64 = 0.0;

    // 解析所有 model usage 条目
    for mu in &amount.data.biz_data.total {
        for e in &mu.usage {
            let val = e.amount.parse::<f64>().unwrap_or(0.0);
            match e.kind.as_str() {
                "REQUEST" => total_requests += val,
                "PROMPT_TOKEN" => total_prompt_tokens += val,
                "PROMPT_CACHE_HIT_TOKEN" => {
                    total_prompt_cache_hit += val;
                    total_prompt_tokens += val;
                }
                "PROMPT_CACHE_MISS_TOKEN" => {
                    total_prompt_tokens += val;
                }
                "RESPONSE_TOKEN" => {
                    total_response_tokens += val;
                }
                _ => {}
            }
        }
    }

    // 汇总 cost（biz_data 是数组，取第一个元素）
    if let Some(first_biz) = cost.data.biz_data.first() {
        for mc in &first_biz.total {
            for e in &mc.usage {
                if e.kind != "REQUEST" {
                    total_cost += e.amount.parse::<f64>().unwrap_or(0.0);
                }
            }
        }
    }

    let total_tokens = total_prompt_tokens + total_response_tokens;

    // 当月消费
    metrics.push(Metric {
        key: "total_cost".into(),
        display_name: "本月消耗".into(),
        kind: MetricKind::Amount { used: total_cost, limit: 0.0, unit: "¥".into() },
        resets_at: None, trend: vec![], category: Some("cost".into()),
    });

    // 请求次数
    if total_requests > 0.0 {
        metrics.push(Metric {
            key: "total_requests".into(),
            display_name: "请求次数".into(),
            kind: MetricKind::Amount { used: total_requests, limit: 0.0, unit: "次".into() },
            resets_at: None, trend: vec![], category: Some("requests".into()),
        });
    }

    // Token 总量
    if total_tokens > 0.0 {
        metrics.push(Metric {
            key: "total_tokens".into(),
            display_name: "Token 总量".into(),
            kind: MetricKind::Amount { used: total_tokens, limit: 0.0, unit: "token".into() },
            resets_at: None, trend: vec![], category: Some("tokens".into()),
        });
    }

    // 输入 / 缓存 / 输出
    if total_prompt_tokens > 0.0 {
        metrics.push(Metric {
            key: "prompt_tokens".into(),
            display_name: "输入 Token".into(),
            kind: MetricKind::Amount { used: total_prompt_tokens, limit: 0.0, unit: "token".into() },
            resets_at: None, trend: vec![], category: Some("prompt_tokens".into()),
        });
    }
    if total_prompt_cache_hit > 0.0 {
        let rate = if total_prompt_tokens > 0.0 { (total_prompt_cache_hit / total_prompt_tokens * 100.0).round() as u64 } else { 0 };
        metrics.push(Metric {
            key: "cache_hit".into(),
            display_name: format!("缓存命中 ({rate}%)"),
            kind: MetricKind::Amount { used: total_prompt_cache_hit, limit: 0.0, unit: "token".into() },
            resets_at: None, trend: vec![], category: Some("cache_hit".into()),
        });
    }
    if total_response_tokens > 0.0 {
        metrics.push(Metric {
            key: "response_tokens".into(),
            display_name: "输出 Token".into(),
            kind: MetricKind::Amount { used: total_response_tokens, limit: 0.0, unit: "token".into() },
            resets_at: None, trend: vec![], category: Some("response_tokens".into()),
        });
    }

    metrics
}

fn model_display_name(model: &str) -> String {
    match model {
        m if m.starts_with("deepseek-v4-flash") => "V4 Flash".into(),
        m if m.starts_with("deepseek-v4-pro") => "V4 Pro".into(),
        "deepseek-chat" => "Chat".into(),
        "deepseek-coder" => "Coder".into(),
        _ => model.replace("deepseek-", "DeepSeek ").replace('-', " "),
    }
}

/// 从 ModelUsage 数组汇总某个模型的 token 数据
fn sum_model_tokens(models: &[ModelUsage], model: &str) -> (f64, f64, f64, f64) {
    let mut tokens = 0.0;
    let mut hit = 0.0;
    let mut miss = 0.0;
    let mut response = 0.0;
    for mu in models {
        if mu.model != model { continue; }
        for e in &mu.usage {
            let val = e.amount.parse::<f64>().unwrap_or(0.0);
            match e.kind.as_str() {
                "PROMPT_TOKEN" => tokens += val,
                "PROMPT_CACHE_HIT_TOKEN" => { hit += val; tokens += val; }
                "PROMPT_CACHE_MISS_TOKEN" => { miss += val; tokens += val; }
                "RESPONSE_TOKEN" => { response += val; tokens += val; }
                _ => {}
            }
        }
    }
    (tokens, hit, miss, response)
}

/// 构建每日用量数组（供前端柱状图）
fn build_daily_usage(amount: &UsageAmountResp, cost: &UsageCostResp) -> Vec<DailyUsage> {
    use std::collections::BTreeMap;

    // cost by date (从第一个 biz_data 的 days 中取)
    let mut cost_by_date: BTreeMap<String, f64> = BTreeMap::new();
    if let Some(first_biz) = cost.data.biz_data.first() {
        for dc in &first_biz.days {
            for mc in &dc.data {
                for e in &mc.usage {
                    if e.kind != "REQUEST" {
                        *cost_by_date.entry(dc.date.clone()).or_default() +=
                            e.amount.parse::<f64>().unwrap_or(0.0);
                    }
                }
            }
        }
    }

    let mut days: Vec<DailyUsage> = amount
        .data
        .biz_data
        .days
        .iter()
        .map(|day| {
            let (flash_tokens, flash_hit, flash_miss, flash_resp) =
                sum_model_tokens(&day.data, "deepseek-v4-flash");
            let (pro_tokens, pro_hit, pro_miss, pro_resp) =
                sum_model_tokens(&day.data, "deepseek-v4-pro");
            let total_cost = cost_by_date.get(&day.date).copied().unwrap_or(0.0);
            DailyUsage {
                date: day.date.clone(),
                flash_tokens,
                flash_cache_hit: flash_hit,
                flash_cache_miss: flash_miss,
                flash_response: flash_resp,
                pro_tokens,
                pro_cache_hit: pro_hit,
                pro_cache_miss: pro_miss,
                pro_response: pro_resp,
                total_tokens: flash_tokens + pro_tokens,
                total_cost,
            }
        })
        .collect();

    days.sort_by(|a, b| a.date.cmp(&b.date));
    days
}

/// 构建按模型的汇总数据
fn build_model_summary(amount: &UsageAmountResp, cost: &UsageCostResp) -> Vec<ModelUsageSummary> {
    let mut models: Vec<ModelUsageSummary> = Vec::new();

    for (model_key, key, name) in &[
        ("deepseek-v4-flash", "flash", "V4 Flash"),
        ("deepseek-v4-pro", "pro", "V4 Pro"),
    ] {
        let mut total_tokens = 0.0;
        let mut request_count = 0.0;
        let mut cache_hit = 0.0;
        let mut cache_miss = 0.0;
        let mut response_tokens = 0.0;

        for mu in &amount.data.biz_data.total {
            if mu.model != *model_key { continue; }
            for e in &mu.usage {
                let val = e.amount.parse::<f64>().unwrap_or(0.0);
                match e.kind.as_str() {
                    "REQUEST" => request_count += val,
                    "PROMPT_TOKEN" => total_tokens += val,
                    "PROMPT_CACHE_HIT_TOKEN" => { cache_hit += val; total_tokens += val; }
                    "PROMPT_CACHE_MISS_TOKEN" => { cache_miss += val; total_tokens += val; }
                    "RESPONSE_TOKEN" => { response_tokens += val; total_tokens += val; }
                    _ => {}
                }
            }
        }

        let mut cost_total = 0.0;
        if let Some(first_biz) = cost.data.biz_data.first() {
            for mc in &first_biz.total {
                if mc.model != *model_key { continue; }
                for e in &mc.usage {
                    if e.kind != "REQUEST" {
                        cost_total += e.amount.parse::<f64>().unwrap_or(0.0);
                    }
                }
            }
        }

        if total_tokens > 0.0 || request_count > 0.0 || cost_total > 0.0 {
            models.push(ModelUsageSummary {
                key: (*key).into(),
                name: (*name).into(),
                total_tokens,
                request_count,
                cache_hit_tokens: cache_hit,
                cache_miss_tokens: cache_miss,
                response_tokens,
                cost: cost_total,
            });
        }
    }

    models
}

// ──────────────────────────────────────────────────────────────
// WebView token sync helpers
// ──────────────────────────────────────────────────────────────

static USAGE_TOKEN_VALID: std::sync::OnceLock<Arc<RwLock<bool>>> = std::sync::OnceLock::new();

fn token_valid_state() -> Arc<RwLock<bool>> {
    USAGE_TOKEN_VALID.get_or_init(|| Arc::new(RwLock::new(false))).clone()
}

/// 验证 usage token 是否有效
pub async fn validate_usage_token(token: &str) -> bool {
    let client = proxy::build_client();
    let now = chrono::Utc::now();
    let month = now.format("%m").to_string();
    let year = now.format("%Y").to_string();
    let month_u: u32 = month.parse().unwrap_or(1);
    let year_u: u32 = year.parse().unwrap_or(2026);
    let url = format!(
        "https://platform.deepseek.com/api/v0/usage/amount?month={}&year={}",
        month_u, year_u
    );
    match client
        .get(&url)
        .headers(usage_headers(token))
        .send()
        .await
    {
        Ok(r) => r.status().is_success(),
        Err(_) => false,
    }
}

/// 用量 token 捕获成功后的回调
pub async fn on_usage_token_captured(token: String) {
    if validate_usage_token(&token).await {
        if let Err(e) = secrets::save_usage_token(&token) {
            log::error!("保存 usage_token 失败: {e}");
            return;
        }
        *token_valid_state().write().await = true;
        log::info!("usage_token 验证并保存成功");
    } else {
        log::warn!("usage_token 验证失败（HTTP 非 2xx），丢弃");
    }
}
