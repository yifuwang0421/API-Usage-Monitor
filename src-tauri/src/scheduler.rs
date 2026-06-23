use std::collections::HashMap;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::cache;
use crate::config::{effective_interval, load_config};
use crate::models::{MetricKind, Status, UsageSnapshot, Vendor};
use crate::providers::{
    anthropic::AnthropicProvider, copilot::CopilotProvider, deepseek::DeepSeekProvider,
    gemini::GeminiProvider, kimi::KimiProvider, minimax::MiniMaxProvider,
    openai::OpenAiProvider, openrouter::OpenRouterProvider, zai::ZaiProvider, Provider,
};

/// 告警阈值（百分比）
const ALERT_THRESHOLD: f64 = 80.0;

/// 检查快照中的百分比指标，超过阈值时发送通知（带去重，避免每次轮询都弹）
async fn check_and_alert(app: &AppHandle, snap: &UsageSnapshot, alerted: &AlertState) {
    use tauri_plugin_notification::NotificationExt;
    for m in &snap.metrics {
        if let MetricKind::Percentage { used_pct } = &m.kind {
            let key = format!("{:?}_{}", snap.vendor, m.key);
            if *used_pct >= ALERT_THRESHOLD {
                // 仅在该指标首次越过阈值（或重置后重新越过）时告警
                if alerted.should_alert(&key, *used_pct).await {
                    let pct = used_pct.round() as i32;
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("{} 用量告警", snap.label))
                        .body(format!("{} 已达 {}%，请关注用量", m.display_name, pct))
                        .show();
                }
            } else {
                // 用量回落到阈值以下，清除告警标记，下次再越过时会重新告警
                alerted.clear(&key).await;
            }
        }
    }
}

/// 构造某厂商的 provider 实例
fn make_provider(v: Vendor) -> Box<dyn Provider> {
    match v {
        Vendor::Anthropic => Box::new(AnthropicProvider),
        Vendor::Openai => Box::new(OpenAiProvider),
        Vendor::Openrouter => Box::new(OpenRouterProvider),
        Vendor::Deepseek => Box::new(DeepSeekProvider),
        Vendor::Zai => Box::new(ZaiProvider),
        Vendor::Minimax => Box::new(MiniMaxProvider),
        Vendor::Kimi => Box::new(KimiProvider),
        Vendor::Gemini => Box::new(GeminiProvider),
        Vendor::Copilot => Box::new(CopilotProvider),
    }
}

/// 告警去重状态：记录每个指标上次告警时的百分比，避免重复弹窗
#[derive(Default)]
pub struct AlertState {
    last_alerted: Mutex<HashMap<String, f64>>,
}

impl AlertState {
    /// 是否应告警：仅当该指标此前未告警，或告警后回落又重新越过阈值
    pub async fn should_alert(&self, key: &str, pct: f64) -> bool {
        let mut guard = self.last_alerted.lock().await;
        if let Some(prev) = guard.get(key) {
            // 已告警过且仍在上次水平附近（±2%），不重复
            if (pct - prev).abs() < 2.0 {
                return false;
            }
        }
        guard.insert(key.to_string(), pct);
        true
    }
    pub async fn clear(&self, key: &str) {
        let mut guard = self.last_alerted.lock().await;
        guard.remove(key);
    }
}

/// 调度器：为每个已启用厂商维持一个独立的轮询任务
pub struct Scheduler {
    handles: Arc<Mutex<HashMap<Vendor, JoinHandle<()>>>>,
    alerted: Arc<AlertState>,
}

impl Scheduler {
    pub fn new() -> Self {
        Self {
            handles: Arc::new(Mutex::new(HashMap::new())),
            alerted: Arc::new(AlertState::default()),
        }
    }

    /// 根据当前配置启动/重启所有轮询任务
    pub async fn restart(&self, app: AppHandle) {
        let mut handles = self.handles.lock().await;
        // 停止旧任务
        for (_, h) in handles.drain() {
            h.abort();
        }

        let cfg = load_config();
        // 收集已启用厂商，仅用于诊断日志
        let enabled_vendors: Vec<Vendor> = Vendor::all()
            .iter()
            .copied()
            .filter(|v| cfg.vendors.get(v).map(|c| c.enabled).unwrap_or(false))
            .collect();
        log::info!(
            "scheduler.restart: 已启用 = {:?}, 全局间隔 = {}s",
            enabled_vendors,
            cfg.global_interval_sec
        );

        for v in Vendor::all() {
            let enabled = cfg.vendors.get(v).map(|c| c.enabled).unwrap_or(false);
            if !enabled {
                continue;
            }
            let interval = effective_interval(&cfg, *v);
            let app = app.clone();
            let alerted = self.alerted.clone();
            let provider = make_provider(*v);
            let vendor = *v;
            let h = tokio::spawn(async move {
                loop {
                    log::info!("[{vendor:?}] fetch 开始 (interval={interval}s)");
                    let snap = provider.fetch().await;
                    log::info!(
                        "[{vendor:?}] fetch 结束 status={:?} metrics={} err={:?}",
                        snap.status,
                        snap.metrics.len(),
                        snap.error
                    );
                    // 成功则写缓存；失败时尝试回退缓存
                    let final_snap = match snap.status {
                        Status::Ok => {
                            cache::write_cache(&snap);
                            // 用量告警检查
                            check_and_alert(&app, &snap, &alerted).await;
                            snap
                        }
                        Status::Error => {
                            // 回退缓存，若无缓存则保留错误
                            if let Some(cached) = cache::read_cache(&vendor) {
                                log::info!("[{vendor:?}] 拉取失败，回退缓存");
                                cached
                            } else {
                                log::warn!(
                                    "[{vendor:?}] 拉取失败且无缓存可回退，保留错误快照"
                                );
                                snap
                            }
                        }
                        _ => snap,
                    };
                    // 推送前端
                    let _ = app.emit("usage-update", &final_snap);
                    // 也写入内存状态（供 get_all_snapshots 命令读取）
                    if let Some(state) = app.try_state::<crate::AppState>() {
                        state.set_snapshot(final_snap);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
                }
            });
            handles.insert(*v, h);
        }
    }

    /// 立即刷新所有已启用厂商（触发一次即时拉取，不打乱轮询节奏的下一轮）
    pub async fn refresh_all(&self, app: AppHandle) {
        let cfg = load_config();
        log::info!("scheduler.refresh_all: 触发即时刷新");
        for v in Vendor::all() {
            let enabled = cfg.vendors.get(v).map(|c| c.enabled).unwrap_or(false);
            if !enabled {
                continue;
            }
            let app = app.clone();
            let alerted = self.alerted.clone();
            let provider = make_provider(*v);
            let vendor = *v;
            tokio::spawn(async move {
                log::info!("[{vendor:?}] refresh_all fetch 开始");
                let snap = provider.fetch().await;
                log::info!(
                    "[{vendor:?}] refresh_all fetch 结束 status={:?} metrics={} err={:?}",
                    snap.status,
                    snap.metrics.len(),
                    snap.error
                );
                if vendor == Vendor::Openai {
                    log::info!("[OpenAI DEBUG] final_snap status={:?} metrics={:?}", snap.status, snap.metrics.iter().map(|m| (&m.key, &m.kind)).collect::<Vec<_>>());
                }
                let final_snap = match snap.status {
                    Status::Ok => {
                        cache::write_cache(&snap);
                        check_and_alert(&app, &snap, &alerted).await;
                        snap
                    }
                    Status::Error => {
                        if let Some(cached) = cache::read_cache(&vendor) {
                            log::info!("[{vendor:?}] refresh_all 拉取失败，回退缓存");
                            cached
                        } else {
                            snap
                        }
                    }
                    _ => snap,
                };
                let _ = app.emit("usage-update", &final_snap);
                if let Some(state) = app.try_state::<crate::AppState>() {
                    state.set_snapshot(final_snap);
                }
            });
        }
    }

    /// 立即刷新指定厂商（用于 usage_token 捕获后立即刷新 DeepSeek）
    pub async fn refresh_vendor(&self, app: AppHandle, vendor: Vendor) {
        let app = app.clone();
        let alerted = self.alerted.clone();
        let provider = make_provider(vendor);
        let vendor_copy = vendor;
        tokio::spawn(async move {
            log::info!("[{vendor_copy:?}] refresh_vendor fetch 开始");
            let snap = provider.fetch().await;
            let final_snap = match snap.status {
                Status::Ok => {
                    cache::write_cache(&snap);
                    check_and_alert(&app, &snap, &alerted).await;
                    snap
                }
                Status::Error => {
                    if let Some(cached) = cache::read_cache(&vendor_copy) {
                        log::info!("[{vendor_copy:?}] refresh_vendor 拉取失败，回退缓存");
                        cached
                    } else {
                        snap
                    }
                }
                _ => snap,
            };
            let _ = app.emit("usage-update", &final_snap);
            if let Some(state) = app.try_state::<crate::AppState>() {
                state.set_snapshot(final_snap);
            }
        });
    }
}
