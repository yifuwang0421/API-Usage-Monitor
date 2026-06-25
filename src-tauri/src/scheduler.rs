use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, Runtime};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::task::{JoinHandle, JoinSet};

use crate::cache;
use crate::config::{effective_interval, AppConfig, ConfigStore};
use crate::models::{MetricKind, Status, UsageSnapshot, Vendor};
use crate::providers::{
    anthropic::AnthropicProvider, copilot::CopilotProvider, deepseek::DeepSeekProvider,
    gemini::GeminiProvider, kimi::KimiProvider, minimax::MiniMaxProvider,
    openai::OpenAiProvider, openrouter::OpenRouterProvider, zai::ZaiProvider, Provider,
};

fn should_trigger_alert(used_pct: f64, remaining_threshold: f64) -> bool {
    (100.0 - used_pct).clamp(0.0, 100.0) <= remaining_threshold
}

/// 检查百分比配额的剩余额度，并在低于用户阈值时发送一次通知。
async fn check_and_alert<R: Runtime>(
    app: &AppHandle<R>,
    snap: &UsageSnapshot,
    alerted: &AlertState,
) {
    use tauri_plugin_notification::NotificationExt;
    let threshold = app
        .try_state::<std::sync::Arc<ConfigStore>>()
        .map(|store| store.get().alert_remaining_threshold)
        .unwrap_or(20.0);
    for m in &snap.metrics {
        if let MetricKind::Percentage { used_pct } = &m.kind {
            let key = format!("{:?}_{}", snap.vendor, m.key);
            let remaining = (100.0 - used_pct).clamp(0.0, 100.0);
            if should_trigger_alert(*used_pct, threshold) {
                if alerted.should_alert(&key).await {
                    let pct = remaining.round() as i32;
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("{} 额度提醒", snap.label))
                        .body(format!("{} 仅剩 {}%，请关注额度", m.display_name, pct))
                        .show();
                }
            } else {
                alerted.clear(&key).await;
            }
        }
    }
}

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

#[derive(Default)]
pub struct AlertState {
    alerted: Mutex<HashSet<String>>,
}

impl AlertState {
    pub async fn should_alert(&self, key: &str) -> bool {
        let mut guard = self.alerted.lock().await;
        if guard.contains(key) {
            return false;
        }
        guard.insert(key.to_string());
        true
    }

    pub async fn clear(&self, key: &str) {
        let mut guard = self.alerted.lock().await;
        guard.remove(key);
    }
}

/// 实时请求失败时保留缓存数据与原始更新时间，同时附上本次失败原因。
fn mark_cached_error(mut cached: UsageSnapshot, error: Option<String>) -> UsageSnapshot {
    cached.status = Status::Stale;
    cached.error = error.or_else(|| Some("实时更新失败".into()));
    cached
}

fn cached_with_error(vendor: &Vendor, error: Option<String>) -> Option<UsageSnapshot> {
    cache::read_cache(vendor).map(|cached| mark_cached_error(cached, error))
}

enum FlightEntry {
    Leader(OwnedMutexGuard<()>),
    Follower(OwnedMutexGuard<()>),
}

async fn enter_flight(lock: Arc<Mutex<()>>) -> FlightEntry {
    match lock.clone().try_lock_owned() {
        Ok(guard) => FlightEntry::Leader(guard),
        Err(_) => FlightEntry::Follower(lock.lock_owned().await),
    }
}

async fn perform_refresh<R: Runtime>(
    app: &AppHandle<R>,
    alerted: &AlertState,
    vendor: Vendor,
) -> UsageSnapshot {
    log::info!("[{vendor:?}] fetch 开始");
    let snap = make_provider(vendor).fetch().await;
    log::info!(
        "[{vendor:?}] fetch 结束 status={:?} metrics={} err={:?}",
        snap.status,
        snap.metrics.len(),
        snap.error
    );

    let final_snap = match snap.status {
        Status::Ok => {
            cache::write_cache(&snap);
            check_and_alert(app, &snap, alerted).await;
            snap
        }
        Status::Error => {
            if let Some(cached) = cached_with_error(&vendor, snap.error.clone()) {
                log::info!("[{vendor:?}] 拉取失败，回退缓存并保留错误原因");
                cached
            } else {
                log::warn!("[{vendor:?}] 拉取失败且无缓存可回退");
                snap
            }
        }
        _ => snap,
    };

    let _ = app.emit("usage-update", &final_snap);
    if let Some(state) = app.try_state::<crate::AppState>() {
        state.set_snapshot(final_snap.clone());
    }
    final_snap
}

/// 调度器：每个厂商拥有独立 single-flight 锁，不同厂商可并行。
pub struct Scheduler {
    handles: Arc<Mutex<HashMap<Vendor, JoinHandle<()>>>>,
    flight_locks: HashMap<Vendor, Arc<Mutex<()>>>,
    alerted: Arc<AlertState>,
}

impl Scheduler {
    pub fn new() -> Self {
        let flight_locks = Vendor::all()
            .iter()
            .copied()
            .map(|vendor| (vendor, Arc::new(Mutex::new(()))))
            .collect();
        Self {
            handles: Arc::new(Mutex::new(HashMap::new())),
            flight_locks,
            alerted: Arc::new(AlertState::default()),
        }
    }

    fn flight_lock(&self, vendor: Vendor) -> Arc<Mutex<()>> {
        self.flight_locks
            .get(&vendor)
            .expect("all vendors must have a flight lock")
            .clone()
    }

    /// 同一厂商已有请求时，等待该请求完成并复用其最新快照。
    async fn refresh_single_flight<R: Runtime>(
        &self,
        app: AppHandle<R>,
        vendor: Vendor,
    ) -> UsageSnapshot {
        let lock = self.flight_lock(vendor);
        match enter_flight(lock).await {
            FlightEntry::Leader(_guard) => perform_refresh(&app, &self.alerted, vendor).await,
            FlightEntry::Follower(_guard) => {
                log::info!("[{vendor:?}] 已有请求进行中，等待并复用结果");
                app.try_state::<crate::AppState>()
                    .and_then(|state| state.get_snapshot(vendor))
                    .unwrap_or_else(|| {
                        UsageSnapshot::error(vendor, "刷新已完成，但未能读取最新快照")
                    })
            }
        }
    }

    fn spawn_vendor_task<R: Runtime>(
        &self,
        app: AppHandle<R>,
        vendor: Vendor,
        interval: u64,
        immediate: bool,
    ) -> JoinHandle<()> {
        let lock = self.flight_lock(vendor);
        let alerted = self.alerted.clone();
        tokio::spawn(async move {
            if !immediate {
                tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
            }
            loop {
                match enter_flight(lock.clone()).await {
                    FlightEntry::Leader(_guard) => {
                        perform_refresh(&app, &alerted, vendor).await;
                    }
                    FlightEntry::Follower(_guard) => {
                        log::info!("[{vendor:?}] 轮询等待进行中的刷新");
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
            }
        })
    }

    /// 根据配置重建全部轮询任务。
    pub async fn restart<R: Runtime>(
        &self,
        app: AppHandle<R>,
        config: AppConfig,
        immediate: bool,
    ) {
        let mut handles = self.handles.lock().await;
        for (_, handle) in handles.drain() {
            handle.abort();
        }

        let enabled_vendors: Vec<Vendor> = Vendor::all()
            .iter()
            .copied()
            .filter(|vendor| {
                config
                    .vendors
                    .get(vendor)
                    .map(|vendor_config| vendor_config.enabled)
                    .unwrap_or(false)
            })
            .collect();
        log::info!(
            "scheduler.restart: 已启用 = {:?}, 全局间隔 = {}s",
            enabled_vendors,
            config.global_interval_sec
        );

        for vendor in enabled_vendors {
            let interval = effective_interval(&config, vendor);
            let handle = self.spawn_vendor_task(app.clone(), vendor, interval, immediate);
            handles.insert(vendor, handle);
        }
    }

    /// 新启用厂商：只启动该厂商并立即拉取一次。
    pub async fn start_vendor<R: Runtime>(
        &self,
        app: AppHandle<R>,
        vendor: Vendor,
        config: &AppConfig,
    ) {
        let interval = effective_interval(config, vendor);
        let mut handles = self.handles.lock().await;
        if let Some(handle) = handles.remove(&vendor) {
            handle.abort();
        }
        handles.insert(
            vendor,
            self.spawn_vendor_task(app, vendor, interval, true),
        );
    }

    /// 禁用厂商：只停止该厂商的轮询任务。
    pub async fn stop_vendor(&self, vendor: Vendor) {
        if let Some(handle) = self.handles.lock().await.remove(&vendor) {
            handle.abort();
        }
    }

    /// 刷新间隔变化：重建计时任务，但首轮等待新间隔，避免保存即请求。
    pub async fn reschedule<R: Runtime>(&self, app: AppHandle<R>, config: AppConfig) {
        self.restart(app, config, false).await;
    }

    /// 并行刷新所有已启用厂商，并等待全部完成或复用已有请求的结果。
    pub async fn refresh_all<R: Runtime>(&self, app: AppHandle<R>) {
        let config = app
            .try_state::<std::sync::Arc<ConfigStore>>()
            .map(|store| store.get())
            .unwrap_or_default();
        let mut tasks = JoinSet::new();
        for vendor in Vendor::all().iter().copied() {
            let enabled = config
                .vendors
                .get(&vendor)
                .map(|vendor_config| vendor_config.enabled)
                .unwrap_or(false);
            if !enabled {
                continue;
            }

            let app = app.clone();
            let lock = self.flight_lock(vendor);
            let alerted = self.alerted.clone();
            tasks.spawn(async move {
                match enter_flight(lock).await {
                    FlightEntry::Leader(_guard) => perform_refresh(&app, &alerted, vendor).await,
                    FlightEntry::Follower(_guard) => {
                        log::info!("[{vendor:?}] 全量刷新等待并复用进行中的请求");
                        app.try_state::<crate::AppState>()
                            .and_then(|state| state.get_snapshot(vendor))
                            .unwrap_or_else(|| {
                                UsageSnapshot::error(
                                    vendor,
                                    "刷新已完成，但未能读取最新快照",
                                )
                            })
                    }
                }
            });
        }

        while let Some(result) = tasks.join_next().await {
            if let Err(error) = result {
                log::error!("refresh_all task failed: {error}");
            }
        }
    }

    /// 刷新指定厂商，并等待完成。
    pub async fn refresh_vendor<R: Runtime>(
        &self,
        app: AppHandle<R>,
        vendor: Vendor,
    ) -> UsageSnapshot {
        self.refresh_single_flight(app, vendor).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::sync::{oneshot, Mutex};

    use super::{enter_flight, mark_cached_error, should_trigger_alert, AlertState, FlightEntry};
    use crate::models::{Status, UsageSnapshot, Vendor};

    #[tokio::test]
    async fn concurrent_call_waits_as_follower() {
        let lock = Arc::new(Mutex::new(()));
        let leader = enter_flight(lock.clone()).await;
        assert!(matches!(leader, FlightEntry::Leader(_)));

        let (tx, rx) = oneshot::channel();
        let waiter = tokio::spawn(async move {
            let entry = enter_flight(lock).await;
            let _ = tx.send(matches!(entry, FlightEntry::Follower(_)));
        });

        tokio::task::yield_now().await;
        drop(leader);

        assert!(rx.await.unwrap());
        waiter.await.unwrap();
    }

    #[test]
    fn stale_fallback_preserves_cache_time_and_attaches_error() {
        let mut cached = UsageSnapshot::not_configured(Vendor::Minimax);
        cached.last_updated = 1_700_000_000;
        cached.status = Status::Ok;

        let stale = mark_cached_error(cached, Some("HTTP 401".into()));

        assert!(matches!(stale.status, Status::Stale));
        assert_eq!(stale.last_updated, 1_700_000_000);
        assert_eq!(stale.error.as_deref(), Some("HTTP 401"));
    }

    #[test]
    fn remaining_threshold_uses_remaining_percentage() {
        assert!(should_trigger_alert(80.0, 20.0));
        assert!(should_trigger_alert(100.0, 20.0));
        assert!(!should_trigger_alert(79.9, 20.0));
    }

    #[tokio::test]
    async fn alert_is_sent_once_until_quota_recovers() {
        let state = AlertState::default();
        assert!(state.should_alert("openai_session").await);
        assert!(!state.should_alert("openai_session").await);
        state.clear("openai_session").await;
        assert!(state.should_alert("openai_session").await);
    }
}
