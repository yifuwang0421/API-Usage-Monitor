use async_trait::async_trait;
use std::process::Command;
use crate::models::{UsageSnapshot, Vendor};
use crate::providers::Provider;

/// Google Gemini 用量查询（通过 Gemini CLI）
///
/// Gemini CLI 通过 OAuth 登录态认证，支持每日 1000 请求的免费配额。
/// 由于 Gemini CLI 本身不提供用量查询子命令，这里：
/// 1. 检测 CLI 是否已安装
/// 2. 尝试运行 CLI 验证认证是否有效
/// 3. 如果认证有效，返回配额信息提示
pub struct GeminiProvider;

/// 检测 gemini CLI 是否已安装
pub fn cli_installed() -> bool {
    Command::new("gemini")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 尝试以非交互模式运行 gemini CLI，验证认证是否有效
/// 成功返回 true
fn check_cli_authenticated() -> bool {
    // 使用 -p 执行单次提示，--output-format json 输出 JSON
    // 如果未认证会失败或需要浏览器登录
    let output = Command::new("gemini")
        .args(["-p", "hello", "--output-format", "json"])
        .output();

    match output {
        Ok(o) => o.status.success(),
        Err(_) => false,
    }
}

#[async_trait]
impl Provider for GeminiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Gemini
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Gemini;

        // Step 1: 检测 CLI 是否已安装
        if !cli_installed() {
            return UsageSnapshot::error(
                v,
                "Gemini CLI 未安装。请运行: npm install -g @google/gemini-cli".to_string(),
            );
        }

        // Step 2: 检测 CLI 认证状态
        if !check_cli_authenticated() {
            return UsageSnapshot::error(
                v,
                "Gemini CLI 未认证。请运行 gemini 并完成 Google 账号登录".to_string(),
            );
        }

        // CLI 已安装且已认证
        // Gemini CLI 免费配额：60 请求/分钟，1000 请求/天
        // 由于 CLI 不提供用量查询，返回配额信息提示
        log::info!("[Gemini] CLI 已安装且已认证，但 CLI 暂不支持实时用量查询");
        UsageSnapshot::error(
            v,
            "Gemini CLI 已认证（免费配额：60次/分钟，1000次/天）。CLI 暂不支持实时用量查询。".to_string(),
        )
    }
}
