mod cache;
mod config;
mod models;
mod providers;
mod proxy;
mod scheduler;
mod secrets;

use crate::providers::deepseek;

use std::collections::HashMap;
use std::sync::Arc;

use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, TrayIconBuilder, TrayIconEvent},
    Manager, State,
};
use std::sync::RwLock;

use models::{UsageSnapshot, Vendor};
use scheduler::Scheduler;

/// 内存中的快照状态，供前端命令查询
#[derive(Default)]
pub struct AppState {
    snapshots: RwLock<HashMap<Vendor, UsageSnapshot>>,
}

impl AppState {
    pub fn new() -> Self {
        Self::default()
    }
    pub async fn get_all(&self) -> Vec<UsageSnapshot> {
        // std::sync::RwLock 的读锁不跨 await（clone 后立即释放），可安全使用
        let m = self.snapshots.read().unwrap();
        let mut list: Vec<UsageSnapshot> = m.values().cloned().collect();
        drop(m);
        log::info!("[get_all] returning {} snapshots", list.len());
        for s in &list {
            log::info!("[get_all] {:?}: status={:?} metrics={}", s.vendor, s.status, s.metrics.len());
        }
        list.sort_by_key(|s| match s.vendor {
            Vendor::Anthropic => 0,
            Vendor::Openai => 1,
            Vendor::Openrouter => 2,
            Vendor::Deepseek => 3,
            Vendor::Zai => 4,
            Vendor::Minimax => 5,
            Vendor::Kimi => 6,
            Vendor::Gemini => 7,
            Vendor::Copilot => 8,
        });
        list
    }
    /// 同步写入（调度器调用）
    pub fn set_snapshot(&self, snap: UsageSnapshot) {
        // 同步写入，避免先前 fire-and-forget spawn 导致快照丢失
        // （get_all 在 spawn task 执行前读取时会拿不到最新快照）
        if let Ok(mut m) = self.snapshots.write() {
            m.insert(snap.vendor, snap);
        }
    }
}

// ===== Tauri 命令 =====

#[tauri::command]
fn get_config() -> config::AppConfig {
    config::load_config()
}

#[tauri::command]
fn save_config(
    config: config::AppConfig,
    app: tauri::AppHandle,
    scheduler: State<'_, Arc<Scheduler>>,
) -> Result<(), String> {
    config::save_config(&config).map_err(|e| e.to_string())?;
    // 配置变更后重启调度器（先 restart 让 handles 复位），再触发一次即时刷新，
    // 这样新启用的厂商可以立即拉一次，避免 restart 把 refresh 任务 abort 的竞态。
    let sched = scheduler.inner().clone();
    tauri::async_runtime::spawn(async move {
        sched.restart(app.clone()).await;
        sched.refresh_all(app).await;
    });
    Ok(())
}

/// 仅持久化主页厂商卡片的自定义排序。
/// 与 `save_config` 不同：只写文件，**不**重启调度器、**不**触发厂商刷新，
/// 避免拖拽排序时反复拉取用量。
#[tauri::command]
fn save_vendor_order(order: Vec<Vendor>) -> Result<(), String> {
    let mut cfg = config::load_config();
    cfg.vendor_order = Some(order);
    config::save_config(&cfg).map_err(|e| e.to_string())
}

#[tauri::command]
fn save_api_key(
    vendor: Vendor,
    key: String,
    app: tauri::AppHandle,
    scheduler: State<'_, Arc<Scheduler>>,
) -> Result<(), String> {
    log::info!("save_api_key: vendor={vendor:?}");
    secrets::save_key(vendor, &key)?;
    // key 变更后只触发即时刷新，不再 restart —— restart 会 abort 上面那次 refresh，
    // 导致用户保存 key 后第一次拉取几乎一定丢失。
    let sched = scheduler.inner().clone();
    tauri::async_runtime::spawn(async move {
        sched.refresh_all(app).await;
    });
    Ok(())
}

#[tauri::command]
fn delete_api_key(
    vendor: Vendor,
    app: tauri::AppHandle,
    scheduler: State<'_, Arc<Scheduler>>,
) -> Result<(), String> {
    log::info!("delete_api_key: vendor={vendor:?}");
    secrets::delete_key(vendor)?;
    let sched = scheduler.inner().clone();
    tauri::async_runtime::spawn(async move {
        sched.restart(app).await;
    });
    Ok(())
}

#[tauri::command]
fn has_api_key(vendor: Vendor) -> bool {
    secrets::has_key(vendor)
}

#[tauri::command]
fn get_api_key(vendor: Vendor) -> Option<String> {
    secrets::load_key(vendor)
}

#[tauri::command]
async fn get_all_snapshots(state: State<'_, AppState>) -> Result<Vec<UsageSnapshot>, String> {
    Ok(state.get_all().await)
}

#[tauri::command]
async fn refresh_all(app: tauri::AppHandle, scheduler: State<'_, Arc<Scheduler>>) -> Result<(), String> {
    scheduler.refresh_all(app).await;
    Ok(())
}

/// 检测 OAuth 登录文件是否存在（Anthropic / OpenAI）
#[tauri::command]
fn check_oauth_status() -> HashMap<String, bool> {
    let mut m = HashMap::new();
    m.insert(
        "anthropic".to_string(),
        providers::anthropic::oauth_file_exists(),
    );
    m.insert(
        "openai".to_string(),
        providers::openai::oauth_file_exists(),
    );
    m
}

// ──────────────────────────────────────────────────────────────
// DeepSeek 用量 Token 同步命令
// ──────────────────────────────────────────────────────────────

/// 启动 WebView 登录同步流程（打开 platform.deepseek.com 登录窗口）
#[tauri::command]
fn start_usage_sync(app: tauri::AppHandle) -> Result<(), String> {
    log::info!("[CMD] start_usage_sync 被调用了！");
    tauri::async_runtime::block_on(deepseek::start_usage_sync_async(app))
}

/// 手动保存 usage_token（从浏览器控制台粘贴）
#[tauri::command]
fn save_usage_token(token: String, app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn(async move {
        deepseek::on_usage_token_captured(token.clone()).await;
        // token 捕获成功后触发一次 DeepSeek 刷新
        if let Some(sched) = app.try_state::<Arc<Scheduler>>() {
            sched.refresh_vendor(app.clone(), models::Vendor::Deepseek).await;
        }
    });
    Ok(())
}

/// 手动清除 usage_token
#[tauri::command]
fn clear_usage_token() {
    secrets::clear_usage_token();
    log::info!("已清除 DeepSeek usage_token");
}

/// 查询是否已保存 usage_token
#[tauri::command]
fn has_usage_token() -> bool {
    secrets::has_usage_token()
}

/// 查询 API Key 是否已保存（DeepSeek 专用）
#[tauri::command]
fn has_deepseek_key() -> bool {
    secrets::has_key(models::Vendor::Deepseek)
}

/// 读取当前窗口位置/大小并写回配置文件
/// 注意：最小化时窗口坐标为 -32000（Windows 隐藏最小化窗口的位置），必须跳过
fn save_window_state(app: &tauri::AppHandle) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    // 最小化状态下不保存（坐标是 -32000，尺寸是 192×46，无意义）
    if w.is_minimized().unwrap_or(false) {
        return;
    }
    let pos = w.outer_position().ok();
    let size = w.outer_size().ok();
    let maximized = w.is_maximized().unwrap_or(false);

    // 校验坐标合理性：跳过负坐标（-32000 等异常值）
    let (x, y) = match pos {
        Some(p) if p.x > -1000 && p.y > -1000 => (Some(p.x), Some(p.y)),
        _ => (None, None),
    };
    // 跳过异常小尺寸（最小化产生的 192×46）
    let (width, height) = match size {
        Some(s) if s.width > 300 && s.height > 300 => (Some(s.width), Some(s.height)),
        _ => (None, None),
    };

    let mut cfg = config::load_config();
    cfg.window = config::WindowState {
        x,
        y,
        width,
        height,
        maximized,
    };
    let _ = config::save_config(&cfg);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 日志写入文件，便于在 GUI 子系统下排查
    let log_path = dirs::config_dir()
        .map(|d| d.join("LLMUsageMonitor").join("app.log"))
        .unwrap_or_else(|| std::path::PathBuf::from("app.log"));
    let _ = std::fs::create_dir_all(log_path.parent().unwrap_or(std::path::Path::new(".")));
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path);
    match log_file {
        Ok(f) => {
            let writer: Box<dyn std::io::Write + Send> = Box::new(f);
            env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
                .format_timestamp_secs()
                .target(env_logger::Target::Pipe(writer))
                .init();
            log::info!("=== 应用启动，日志文件: {} ===", log_path.display());
        }
        Err(_) => {
            env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
                .init();
        }
    }

    let state = AppState::new();
    let scheduler = Arc::new(Scheduler::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // 二次启动：显示并聚焦主窗口
            if let Some(w) = app.get_webview_window("main") {
                show_window(&w);
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .manage(state)
        .manage(scheduler.clone())
        .setup({
            let scheduler = scheduler.clone();
            move |app| {
                // 初始加载缓存快照到内存状态（同步写入，std::sync::RwLock）
                let state = app.state::<AppState>();
                {
                    // 写锁 guard 在内层 block 释放，早于 state 守卫
                    let mut m = match state.snapshots.write() {
                        Ok(g) => g,
                        Err(_) => return Ok(()),
                    };
                    for v in Vendor::all() {
                        if let Some(cached) = cache::read_cache(v) {
                            m.insert(*v, cached);
                        }
                    }
                }
                // 启动调度器
                let app_handle = app.handle().clone();
                let sched = scheduler.clone();
                tauri::async_runtime::spawn(async move {
                    sched.restart(app_handle).await;
                });
                // 恢复窗口位置/大小
                if let Some(w) = app.get_webview_window("main") {
                    let cfg = config::load_config();
                    let ws = &cfg.window;
                    if !ws.is_empty() {
                        if let (Some(x), Some(y)) = (ws.x, ws.y) {
                            let _ = w.set_position(tauri::Position::Physical(
                                tauri::PhysicalPosition::new(x, y),
                            ));
                        }
                        if let (Some(width), Some(height)) = (ws.width, ws.height) {
                            let _ = w.set_size(tauri::Size::Physical(
                                tauri::PhysicalSize::new(width, height),
                            ));
                        }
                        if ws.maximized {
                            let _ = w.maximize();
                        }
                    }
                    // 监听窗口移动/缩放以持久化
                    let app_h = app.handle().clone();
                    w.on_window_event(move |event| {
                        match event {
                            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                                save_window_state(&app_h);
                            }
                            _ => {}
                        }
                    });
                }
                // 构建系统托盘
                build_tray(app.handle())?;
                // 首次启动自动显示主窗口
                if let Some(w) = app.get_webview_window("main") {
                    show_window(&w);
                }
                Ok(())
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            save_vendor_order,
            save_api_key,
            delete_api_key,
            has_api_key,
            get_api_key,
            get_all_snapshots,
            refresh_all,
            check_oauth_status,
            start_usage_sync,
            save_usage_token,
            clear_usage_token,
            has_usage_token,
            has_deepseek_key,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// 构建系统托盘
fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主面板", true, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "刷新", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &refresh, &quit])?;

    let icon = app
        .default_window_icon()
        .expect("无法加载托盘图标")
        .clone();

    let _tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip("API 用量监控")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                log::info!("托盘菜单：显示主面板");
                if let Some(w) = app.get_webview_window("main") {
                    show_window(&w);
                }
            }
            "refresh" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(sched) = app.try_state::<Arc<Scheduler>>() {
                        sched.refresh_all(app.clone()).await;
                    }
                });
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            log::info!("托盘事件: {:?}", event);
            // 双击托盘图标：切换显示/隐藏主面板
            if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    if w.is_minimized().unwrap_or(false) {
                        show_window(&w);
                    } else if w.is_visible().unwrap_or(false) {
                        let _ = w.hide();
                    } else {
                        show_window(&w);
                    }
                }
            }
        })
        .build(app)?;

    Ok(())
}

/// 统一的窗口显示逻辑：取消最小化 + 显示 + 聚焦
fn show_window(w: &tauri::WebviewWindow) {
    let _ = w.unminimize();
    let _ = w.show();
    let _ = w.set_focus();
}
