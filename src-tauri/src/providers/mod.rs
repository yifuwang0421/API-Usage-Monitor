pub mod anthropic;
pub mod copilot;
pub mod deepseek;
pub mod gemini;
pub mod kimi;
pub mod minimax;
pub mod openai;
pub mod openrouter;
pub mod zai;

use async_trait::async_trait;

use crate::models::{UsageSnapshot, Vendor};

/// 每个厂商实现的统一接口
#[async_trait]
pub trait Provider: Send + Sync {
    #[allow(dead_code)]
    fn vendor(&self) -> Vendor;

    /// 拉取用量快照。失败时返回 Error 快照（由调度器决定是否回退缓存）
    async fn fetch(&self) -> UsageSnapshot;
}
