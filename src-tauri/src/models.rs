use serde::{Deserialize, Serialize};

/// 厂商枚举（与前端 Vendor 对应）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Anthropic,
    Openai,
    Openrouter,
    Deepseek,
    Zai,
    Minimax,
    Kimi,
    Gemini,
    Copilot,
}

impl Vendor {
    pub fn all() -> &'static [Vendor] {
        &[
            Vendor::Anthropic,
            Vendor::Openai,
            Vendor::Openrouter,
            Vendor::Deepseek,
            Vendor::Zai,
            Vendor::Minimax,
            Vendor::Kimi,
            Vendor::Gemini,
            Vendor::Copilot,
        ]
    }

    pub fn label(&self) -> &'static str {
        match self {
            Vendor::Anthropic => "Claude",
            Vendor::Openai => "OpenAI Codex",
            Vendor::Openrouter => "OpenRouter",
            Vendor::Deepseek => "DeepSeek",
            Vendor::Zai => "Z.AI (GLM)",
            Vendor::Minimax => "MiniMax",
            Vendor::Kimi => "Kimi",
            Vendor::Gemini => "Gemini",
            Vendor::Copilot => "GitHub Copilot",
        }
    }

    pub fn brand_color(&self) -> &'static str {
        match self {
            Vendor::Anthropic => "#D97757",
            Vendor::Openai => "#10A37F",
            Vendor::Openrouter => "#8B5CF6",
            Vendor::Deepseek => "#4D6BFE",
            Vendor::Zai => "#5B6CFF",
            Vendor::Minimax => "#FF4D4F",
            Vendor::Kimi => "#1A1A1A",
            Vendor::Gemini => "#4DB6AC",
            Vendor::Copilot => "#238636",
        }
    }

    /// 是否需要用户填写 API key（OAuth / CLI 类不需要）
    pub fn needs_key(&self) -> bool {
        matches!(
            self,
            Vendor::Openrouter
                | Vendor::Deepseek
                | Vendor::Zai
                | Vendor::Minimax
                | Vendor::Kimi
                | Vendor::Copilot
        )
    }

    /// 该厂商的默认刷新间隔（秒）
    pub fn default_interval(&self) -> u64 {
        match self {
            // OAuth 类端点限流较严，保守 5 分钟
            Vendor::Anthropic | Vendor::Openai | Vendor::Zai | Vendor::Minimax => 300,
            // 余额类端点较宽松，10 分钟
            Vendor::Openrouter | Vendor::Deepseek | Vendor::Kimi | Vendor::Gemini | Vendor::Copilot => {
                600
            }
        }
    }
}

/// 指标展示类型（与前端 MetricKind 对应）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum MetricKind {
    /// 百分比用量（0-100），用环形进度展示
    Percentage { used_pct: f64 },
    /// 已用/上限数量（如 token 数）
    Amount {
        used: f64,
        limit: f64,
        unit: String,
    },
    /// 余额（货币）
    Balance { amount: f64, currency: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metric {
    pub key: String,
    pub display_name: String,
    pub kind: MetricKind,
    /// 重置时间戳（unix 秒）
    pub resets_at: Option<i64>,
    /// 历史快照序列（百分比或余额值），驱动趋势图
    pub trend: Vec<f64>,
    /// 用量类别，用于区分 tokens / cost / requests（仅 UsageSnapshot 类型有意义）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Stale,
    Error,
    NotConfigured,
}

/// 每日用量明细（用于柱状图）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyUsage {
    pub date: String, // "2026-06-19"
    pub flash_tokens: f64,
    pub flash_cache_hit: f64,
    pub flash_cache_miss: f64,
    pub flash_response: f64,
    pub pro_tokens: f64,
    pub pro_cache_hit: f64,
    pub pro_cache_miss: f64,
    pub pro_response: f64,
    pub total_tokens: f64,
    pub total_cost: f64,
}

/// 模型用量汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageSummary {
    pub key: String,
    pub name: String,
    pub total_tokens: f64,
    pub request_count: f64,
    pub cache_hit_tokens: f64,
    pub cache_miss_tokens: f64,
    pub response_tokens: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSnapshot {
    pub vendor: Vendor,
    pub label: String,
    pub brand_color: String,
    pub metrics: Vec<Metric>,
    pub last_updated: i64,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// DeepSeek 专属：每日用量明细（前端图表用）
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "dailyUsage")]
    pub daily_usage: Option<Vec<DailyUsage>>,
    /// DeepSeek 专属：按模型用量汇总
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "modelUsage")]
    pub model_usage: Option<Vec<ModelUsageSummary>>,
}

impl UsageSnapshot {
    pub fn not_configured(v: Vendor) -> Self {
        Self {
            vendor: v,
            label: v.label().into(),
            brand_color: v.brand_color().into(),
            metrics: vec![],
            last_updated: 0,
            status: Status::NotConfigured,
            error: None,
            daily_usage: None,
            model_usage: None,
        }
    }

    pub fn error(v: Vendor, msg: impl Into<String>) -> Self {
        Self {
            vendor: v,
            label: v.label().into(),
            brand_color: v.brand_color().into(),
            metrics: vec![],
            last_updated: chrono::Utc::now().timestamp(),
            status: Status::Error,
            error: Some(msg.into()),
            daily_usage: None,
            model_usage: None,
        }
    }
}
