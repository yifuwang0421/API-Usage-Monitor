use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::models::Vendor;

/// 单个厂商的非敏感配置
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VendorConfig {
    pub enabled: bool,
    /// MiniMax 国内/海外域名选择
    #[serde(default)]
    pub minimax_region: Option<String>,
    /// 智谱国内 / Z.AI 海外平台选择
    #[serde(default)]
    pub zai_region: Option<String>,
    /// 自定义刷新间隔（秒），0 表示用默认
    #[serde(default)]
    pub interval_override: Option<u64>,
}

impl Default for VendorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            minimax_region: None,
            zai_region: None,
            interval_override: None,
        }
    }
}

/// 应用配置（不含 API key，key 存 keyring）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub vendors: HashMap<Vendor, VendorConfig>,
    #[serde(default = "default_interval")]
    pub global_interval_sec: u64,
    /// 剩余额度低于或等于该百分比时发送系统提醒。
    #[serde(default = "default_alert_remaining_threshold")]
    pub alert_remaining_threshold: f64,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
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
fn default_alert_remaining_threshold() -> f64 {
    20.0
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
                    // 兼容旧版本仅支持 api.z.ai 的行为；用户可在设置中切换国内平台。
                    zai_region: if *v == Vendor::Zai {
                        Some("global".into())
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
            alert_remaining_threshold: 20.0,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConfigChange {
    Theme { value: String },
    GlobalInterval { value: u64 },
    AlertRemainingThreshold { value: f64 },
    VendorEnabled { vendor: Vendor, enabled: bool },
    MinimaxRegion { value: String },
    ZaiRegion { value: String },
}

#[derive(Debug, Clone)]
pub struct ConfigUpdate {
    pub previous: AppConfig,
    pub current: AppConfig,
    pub change: ConfigChange,
}

pub struct ConfigStore {
    path: PathBuf,
    config: Mutex<AppConfig>,
}

impl ConfigStore {
    pub fn new() -> Self {
        Self {
            path: config_path(),
            config: Mutex::new(load_config()),
        }
    }

    #[cfg(test)]
    fn with_path(path: PathBuf, config: AppConfig) -> Self {
        Self {
            path,
            config: Mutex::new(config),
        }
    }

    pub fn get(&self) -> AppConfig {
        self.config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn apply_change(&self, change: ConfigChange) -> std::io::Result<ConfigUpdate> {
        let mut config = self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = config.clone();

        match &change {
            ConfigChange::Theme { value } => config.theme = value.clone(),
            ConfigChange::GlobalInterval { value } => config.global_interval_sec = *value,
            ConfigChange::AlertRemainingThreshold { value } => {
                config.alert_remaining_threshold = *value
            }
            ConfigChange::VendorEnabled { vendor, enabled } => {
                config.vendors.entry(*vendor).or_default().enabled = *enabled;
            }
            ConfigChange::MinimaxRegion { value } => {
                config
                    .vendors
                    .entry(Vendor::Minimax)
                    .or_default()
                    .minimax_region = Some(value.clone());
            }
            ConfigChange::ZaiRegion { value } => {
                config
                    .vendors
                    .entry(Vendor::Zai)
                    .or_default()
                    .zai_region = Some(value.clone());
            }
        }

        write_config(&self.path, &config)?;
        Ok(ConfigUpdate {
            previous,
            current: config.clone(),
            change,
        })
    }

    pub fn update_vendor_order(&self, order: Vec<Vendor>) -> std::io::Result<AppConfig> {
        self.update(|config| config.vendor_order = Some(order))
    }

    pub fn update_window(&self, window: WindowState) -> std::io::Result<AppConfig> {
        self.update(|config| config.window = window)
    }

    fn update(&self, mutate: impl FnOnce(&mut AppConfig)) -> std::io::Result<AppConfig> {
        let mut config = self
            .config
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        mutate(&mut config);
        write_config(&self.path, &config)?;
        Ok(config.clone())
    }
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

fn write_config(path: &PathBuf, cfg: &AppConfig) -> std::io::Result<()> {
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
        .unwrap_or(cfg.global_interval_sec)
}

#[cfg(test)]
mod tests {
    use super::{AppConfig, ConfigChange, ConfigStore, WindowState};
    use crate::models::Vendor;

    fn test_store() -> (ConfigStore, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "llm-usage-monitor-config-{}-{}.json",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        (ConfigStore::with_path(path.clone(), AppConfig::default()), path)
    }

    #[test]
    fn incremental_updates_preserve_unrelated_fields() {
        let (store, path) = test_store();
        store
            .update_vendor_order(vec![Vendor::Kimi, Vendor::Openai])
            .unwrap();
        store
            .update_window(WindowState {
                x: Some(120),
                y: Some(80),
                width: Some(900),
                height: Some(700),
                maximized: false,
            })
            .unwrap();
        store
            .apply_change(ConfigChange::Theme {
                value: "light".into(),
            })
            .unwrap();

        let config = store.get();
        assert_eq!(config.theme, "light");
        assert_eq!(
            config.vendor_order,
            Some(vec![Vendor::Kimi, Vendor::Openai])
        );
        assert_eq!(config.window.x, Some(120));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn effective_interval_falls_back_to_global_setting() {
        let mut config = AppConfig::default();
        config.global_interval_sec = 777;
        assert_eq!(super::effective_interval(&config, Vendor::Openai), 777);
    }

    #[test]
    fn concurrent_partial_updates_do_not_overwrite_each_other() {
        let (store, path) = test_store();
        let store = std::sync::Arc::new(store);

        let theme_store = store.clone();
        let theme = std::thread::spawn(move || {
            theme_store
                .apply_change(ConfigChange::Theme {
                    value: "light".into(),
                })
                .unwrap();
        });
        let order_store = store.clone();
        let order = std::thread::spawn(move || {
            order_store
                .update_vendor_order(vec![Vendor::Openrouter, Vendor::Openai])
                .unwrap();
        });
        let window_store = store.clone();
        let window = std::thread::spawn(move || {
            window_store
                .update_window(WindowState {
                    x: Some(44),
                    y: Some(55),
                    width: Some(880),
                    height: Some(660),
                    maximized: false,
                })
                .unwrap();
        });

        theme.join().unwrap();
        order.join().unwrap();
        window.join().unwrap();

        let config = store.get();
        assert_eq!(config.theme, "light");
        assert_eq!(
            config.vendor_order,
            Some(vec![Vendor::Openrouter, Vendor::Openai])
        );
        assert_eq!(config.window.width, Some(880));
        let _ = std::fs::remove_file(path);
    }
}
