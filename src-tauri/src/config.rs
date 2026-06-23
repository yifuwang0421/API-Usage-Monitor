use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::models::Vendor;

/// 单个厂商的非敏感配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorConfig {
    pub enabled: bool,
    /// MiniMax 国内/海外域名选择
    #[serde(default)]
    pub minimax_region: Option<String>,
    /// 自定义刷新间隔（秒），0 表示用默认
    #[serde(default)]
    pub interval_override: Option<u64>,
}

impl Default for VendorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            minimax_region: None,
            interval_override: None,
        }
    }
}

/// 应用配置（不含 API key，key 存 keyring）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub vendors: HashMap<Vendor, VendorConfig>,
    #[serde(default = "default_interval")]
    pub global_interval_sec: u64,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 持久化的窗口状态（位置 + 大小 + 最大化）
    #[serde(default)]
    pub window: WindowState,
    /// 主页厂商卡片的自定义排序（仅含已启用厂商）。
    /// `None` 表示用 Vendor::all() 的默认顺序。向后兼容旧 config.json。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_order: Option<Vec<Vendor>>,
}

/// 窗口位置/大小状态
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WindowState {
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowState {
    pub fn is_empty(&self) -> bool {
        self.x.is_none() && self.width.is_none()
    }
}

fn default_interval() -> u64 {
    300
}
fn default_theme() -> String {
    "dark".into()
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut vendors = HashMap::new();
        for v in Vendor::all() {
            vendors.insert(
                *v,
                VendorConfig {
                    // OAuth 类默认启用
                    enabled: matches!(v, Vendor::Anthropic | Vendor::Openai),
                    minimax_region: if *v == Vendor::Minimax {
                        Some("cn".into())
                    } else {
                        None
                    },
                    interval_override: None,
                },
            );
        }
        Self {
            vendors,
            global_interval_sec: 300,
            theme: "dark".into(),
            window: WindowState::default(),
            vendor_order: None,
        }
    }
}

/// 配置文件路径：%APPDATA%\LLMUsageMonitor\config.json
fn config_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("LLMUsageMonitor")
        .join("config.json")
}

/// 缓存目录：%APPDATA%\LLMUsageMonitor\cache\
pub fn cache_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("LLMUsageMonitor").join("cache");
    fs::create_dir_all(&dir).ok();
    dir
}

/// 历史快照目录
pub fn history_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("LLMUsageMonitor").join("history");
    fs::create_dir_all(&dir).ok();
    dir
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(s) => match serde_json::from_str(&s) {
            Ok(c) => c,
            Err(e) => {
                log::error!(
                    "config.json 解析失败 ({}), 使用默认配置: {}",
                    path.display(),
                    e
                );
                AppConfig::default()
            }
        },
        Err(e) => {
            log::info!("config.json 不存在或不可读 ({}): {}, 使用默认配置", path.display(), e);
            AppConfig::default()
        }
    }
}

pub fn save_config(cfg: &AppConfig) -> std::io::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let s = serde_json::to_string_pretty(cfg)?;
    fs::write(path, s)
}

/// 该厂商的有效刷新间隔（秒）
pub fn effective_interval(cfg: &AppConfig, v: Vendor) -> u64 {
    cfg.vendors
        .get(&v)
        .and_then(|c| c.interval_override)
        .filter(|i| *i > 0)
        .unwrap_or_else(|| v.default_interval())
}
