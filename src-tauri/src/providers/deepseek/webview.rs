//! DeepSeek 用量 Token 同步 WebView 登录流程
//!
//! 三层提取策略（按优先级）：
//! 1. init_script 钩子：拦截 fetch/XHR 的 Authorization 头 → 写入 document.title
//!    （Tauri initialization_script 在页面 CSP 前运行于主世界，不受 CSP 限制）
//! 2. init_script 扫描器：页面加载后循环扫描 sessionStorage/localStorage → 写入 document.title
//! 3. Rust 侧磁盘缓存扫描：读取 WebView2 Cache_Data，搜索 API 响应中的 token（fallback）
//!
//! 轮询器检测到 DSM_READY: 标题前缀后，验证 → 保存 → 关窗。

use std::fs;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{
    webview::PageLoadEvent, AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder,
};

use super::super::on_usage_token_captured;

const TARGET_URL: &str = "https://platform.deepseek.com";
const POLL_INTERVAL_MS: u64 = 1200;
const TIMEOUT_SECS: u64 = 1800;

static CANCEL_FLAG: AtomicBool = AtomicBool::new(false);

// ──────────────────────────────────────────────────────────────
// 窗口创建
// ──────────────────────────────────────────────────────────────

/// 在指定超时内创建 WebView 窗口（注入 token 捕获脚本）
async fn create_webview_async<R: Runtime>(
    app: AppHandle<R>,
    url: tauri::Url,
    timeout_secs: u64,
) -> Result<tauri::WebviewWindow<R>, String> {
    let app2 = app.clone();
    let url2 = url.clone();
    let init_script = injection_script();
    let init_script2 = init_script.clone();

    let build = tokio::task::spawn(async move {
        WebviewWindowBuilder::new(&app2, "dsm-usage-sync", WebviewUrl::External(url2))
            .title("DeepSeek 登录 - 请完成登录")
            .inner_size(900.0, 700.0)
            .center()
            .resizable(true)
            .focused(true)
            .initialization_script(&init_script)
            .on_page_load(move |webview, payload| {
                if matches!(payload.event(), PageLoadEvent::Finished)
                    && payload
                        .url()
                        .host_str()
                        .is_some_and(|host| host == "platform.deepseek.com")
                {
                    let _ = webview.eval(&init_script2);
                }
            })
            .build()
    });

    match tokio::time::timeout(Duration::from_secs(timeout_secs), build).await {
        Ok(Ok(Ok(w))) => {
            log::info!("WebView 窗口创建成功");
            Ok(w)
        }
        Ok(Ok(Err(e))) => {
            log::error!("WebView 窗口创建失败: {}", e);
            Err(format!("窗口创建失败: {}", e))
        }
        Ok(Err(e)) => {
            log::error!("WebView 创建任务panic: {}", e);
            Err(format!("创建任务panic: {}", e))
        }
        Err(_) => {
            log::error!("WebView 窗口创建超时（{}秒）", timeout_secs);
            Err(format!("窗口创建超时（{}秒）", timeout_secs))
        }
    }
}

// ──────────────────────────────────────────────────────────────
// injection_script — 在 WebView2 主世界运行（不受 CSP 限制）
// ──────────────────────────────────────────────────────────────

/// 注入策略：
///   - 钩子：拦截 fetch / XHR Authorization 头 → deliver()
///   - 扫描：页面加载后 1s/2s/4s 立即扫描 sessionStorage + localStorage
///   - 定时：每 2s 重复扫描 storage
///   - 保活：每 800ms 检查标题是否被 SPA 覆盖，如有则重写
fn injection_script() -> String {
    r#"
(function() {
    if (window.__dsm_token_hook__) return;
    window.__dsm_token_hook__ = true;

    var TITLE_PREFIX = 'DSM_READY:';

    // ── 写入 document.title ──────────────────────────────
    function writeTitle(token) {
        var now = new Date();
        var y = now.getFullYear();
        var m = now.getMonth() + 1;
        try { document.title = TITLE_PREFIX + y + ':' + m + ':' + token; } catch(e) {}
    }

    // ── 提取 token ───────────────────────────────────────
    function tryExtract(value) {
        if (!value || typeof value !== 'string') return null;
        value = value.trim();
        if (value.length < 20) return null;
        // JSON 解析
        try {
            var obj = JSON.parse(value);
            var v = obj && (obj.value || obj.token || obj.access_token || obj.userToken);
            if (v && typeof v === 'string' && v.trim().length >= 20) return v.trim();
        } catch(e) {}
        // 直接就是 token（字母数字 + 常见符号）
        if (/^[A-Za-z0-9\-_\.]{20,}$/.test(value)) return value;
        // Bearer token（header 值是 "Bearer xxx"）
        var m = /Bearer\s+([A-Za-z0-9\-_\.]{20,})/i.exec(value);
        if (m && m[1]) return m[1];
        return null;
    }

    // ── 扫描一个 storage 对象 ─────────────────────────────
    function scanStorage(storage) {
        if (!storage) return null;
        var knownKeys = [
            'userToken','token','authToken','accessToken','access_token',
            'idToken','jwt','auth_token','id_token','bearerToken','bearer_token'
        ];
        // 已知 key
        for (var i = 0; i < knownKeys.length; i++) {
            try {
                var raw = storage.getItem(knownKeys[i]);
                if (raw) { var t = tryExtract(raw); if (t) return t; }
            } catch(e) {}
        }
        // 遍历所有 key（匹配 token/auth 相关）
        try {
            for (var i = 0; i < storage.length; i++) {
                var k = storage.key(i);
                if (k && /token|auth|jwt|bearer/i.test(k)) {
                    var raw = storage.getItem(k);
                    var t = tryExtract(raw);
                    if (t) return t;
                }
            }
        } catch(e) {}
        return null;
    }

    // ── 处理捕获到的 token ────────────────────────────────
    function deliver(token) {
        if (!token || typeof token !== 'string') return;
        token = token.trim();
        if (token.length < 20) return;
        if (window.__dsm_captured_token__ === token) return;
        window.__dsm_captured_token__ = token;
        window.__dsm_token__ = token;
        console.log('[DSM] token captured, length=' + token.length);
        writeTitle(token);
    }

    // ── 立即扫描（已登录场景的核心路径）──────────────────
    function immediateScan() {
        var t = scanStorage(sessionStorage);
        if (!t) t = scanStorage(localStorage);
        if (t) deliver(t);
    }

    setTimeout(immediateScan, 1000);
    setTimeout(immediateScan, 2000);
    setTimeout(immediateScan, 4000);
    setTimeout(immediateScan, 8000);

    // ── 定时保活：防止 SPA 覆盖标题 ─────────────────────
    setInterval(function() {
        var t = window.__dsm_token__;
        if (t && document.title.indexOf(TITLE_PREFIX) !== 0) {
            writeTitle(t);
        }
    }, 800);

    // ── 定时扫描 storage ─────────────────────────────────
    setInterval(function() {
        var t = scanStorage(sessionStorage) || scanStorage(localStorage);
        if (t) deliver(t);
    }, 2000);

    // ── fromAuth: 从 Authorization 头提取 Bearer token ──
    //    注意：value 已经是 "Bearer eyJ..."，直接用正则提取
    function fromAuth(value) {
        if (!value) return;
        var m = /Bearer\s+([A-Za-z0-9\-_\.]{20,})/i.exec(String(value));
        if (m && m[1]) deliver(m[1]);
    }

    // ── 拦截 window.fetch ────────────────────────────────
    var origFetch = window.fetch;
    if (typeof origFetch === 'function') {
        window.fetch = function(input, init) {
            try {
                // 从 Request 对象
                if (input && typeof input.headers !== 'undefined') {
                    if (typeof Headers !== 'undefined' && input.headers instanceof Headers) {
                        fromAuth(input.headers.get('authorization'));
                    }
                }
                // 从 init.headers
                if (init && init.headers) {
                    if (typeof Headers !== 'undefined' && init.headers instanceof Headers) {
                        fromAuth(init.headers.get('authorization'));
                    } else if (Array.isArray(init.headers)) {
                        for (var i = 0; i < init.headers.length; i++) {
                            var h = init.headers[i];
                            if (h && String(h[0]).toLowerCase() === 'authorization') fromAuth(h[1]);
                        }
                    } else if (typeof init.headers === 'object') {
                        for (var k in init.headers) {
                            if (String(k).toLowerCase() === 'authorization') fromAuth(init.headers[k]);
                        }
                    }
                }
            } catch(e) {}
            return origFetch.apply(this, arguments);
        };
    }

    // ── 拦截 XMLHttpRequest.setRequestHeader ─────────────
    if (typeof XMLHttpRequest !== 'undefined' && XMLHttpRequest.prototype) {
        var origSet = XMLHttpRequest.prototype.setRequestHeader;
        XMLHttpRequest.prototype.setRequestHeader = function(name, value) {
            try {
                if (name && String(name).toLowerCase() === 'authorization') fromAuth(value);
            } catch(e) {}
            return origSet.apply(this, arguments);
        };
    }

    console.log('[DSM] token capture hooks v3 installed');
})();
"#
    .to_string()
}

// ──────────────────────────────────────────────────────────────
// WebView2 磁盘缓存读取（fallback）
// ──────────────────────────────────────────────────────────────

/// 读取 WebView2 磁盘缓存文件（允许其他进程同时写入）
fn read_shared_file(path: &std::path::Path) -> Option<String> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2 | 0x4) // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    // 跳过空文件或超大文件（>20MB）
    if metadata.len() == 0 || metadata.len() > 20 * 1024 * 1024 {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut bytes).ok()?;
    // 移除 null 字符，转为 UTF-8
    Some(String::from_utf8_lossy(&bytes).replace('\0', ""))
}

/// 从文本中提取用户 API token
///
/// 匹配模式：`"token":"<token>"` + 后续 1800 字符内含 `"id_profile"` 和 `"feature_gates"`
/// 这是 DeepSeek 平台 `/api/v0/user/profile` 接口响应的特征。
fn extract_token_from_text(text: &str) -> Option<String> {
    let marker = "\"token\":\"";
    let mut search_from = 0usize;

    while let Some(relative_index) = text[search_from..].find(marker) {
        let token_start = search_from + relative_index + marker.len();
        let token_end = token_start + text[token_start..].find('"')?;
        let token = &text[token_start..token_end];

        // 检查 token 后 1800 字符内是否有 profile 特征
        let context_end = (token_end + 1800).min(text.len());
        let context = &text[token_end..context_end];

        if token.len() > 20
            && context.contains("\"id_profile\"")
            && context.contains("\"feature_gates\"")
        {
            log::info!("从磁盘缓存提取到 token，长度={}", token.len());
            return Some(token.to_string());
        }

        search_from = token_end + 1;
    }
    None
}

/// 扫描 WebView2 磁盘缓存，查找 token
fn find_token_in_disk_cache() -> Option<String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let cache_dir = PathBuf::from(local_app_data)
        .join("com.llm-usage-monitor.app") // tauri.conf.json identifier
        .join("EBWebView")
        .join("Default")
        .join("Cache")
        .join("Cache_Data");

    let entries = fs::read_dir(&cache_dir).ok()?;
    let mut count = 0u32;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(text) = read_shared_file(&path) {
            if let Some(token) = extract_token_from_text(&text) {
                return Some(token);
            }
            count += 1;
            // 最多扫 200 个缓存文件
            if count > 200 {
                break;
            }
        }
    }

    None
}

// ──────────────────────────────────────────────────────────────
// 轮询主循环
// ──────────────────────────────────────────────────────────────

async fn poll_window_title<R: Runtime>(window: tauri::WebviewWindow<R>, app: AppHandle<R>) {
    let mut attempts = 0u64;
    let max_attempts = TIMEOUT_SECS * 1000 / POLL_INTERVAL_MS;
    CANCEL_FLAG.store(false, Ordering::SeqCst);

    // 等页面加载 + SPA 初始化
    tokio::time::sleep(Duration::from_secs(5)).await;

    log::info!(
        "开始轮询 token（每 {}ms，最长 {}s）",
        POLL_INTERVAL_MS,
        TIMEOUT_SECS
    );

    while !CANCEL_FLAG.load(Ordering::SeqCst) && attempts < max_attempts {
        attempts += 1;

        // ── 通道 A：检查 window.title() 是否有 DSM_READY: ──
        if let Ok(title) = window.title() {
            if attempts % 20 == 0 {
                log::info!("[轮询 {}] 窗口标题: {}", attempts, title);
            }
            if let Some((token, year, month)) = parse_title_token(&title) {
                if token.len() >= 20 {
                    log::info!(
                        "init_script 捕获到 token（标题通道），长度={}, 轮询={}",
                        token.len(),
                        attempts
                    );
                    if verify_token_before_save(&token, month, year).await {
                        finish_capture(&app, &window, token).await;
                        return;
                    }
                    log::warn!("init_script 捕获的 token 验证未通过，继续等待...");
                }
            }
        } else if attempts > 5 {
            log::info!("无法读取窗口标题，窗口可能已关闭");
            break;
        }

        // ── 通道 B：每 3 轮读取 WebView2 磁盘缓存 ──
        if attempts % 3 == 0 {
            log::debug!("[轮询 {}] 扫描磁盘缓存...", attempts);
            if let Some(token) = find_token_in_disk_cache() {
                log::info!(
                    "磁盘缓存捕获到 token，长度={}, 轮询={}",
                    token.len(),
                    attempts
                );
                if verify_token_before_save(&token, 0, 0).await {
                    finish_capture(&app, &window, token).await;
                    return;
                }
                log::warn!("磁盘缓存 token 验证未通过，继续等待...");
            }
        }

        tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
    }

    log::warn!(
        "轮询结束（attempts={}, cancelled={}），关闭登录窗口",
        attempts,
        CANCEL_FLAG.load(Ordering::SeqCst)
    );
    let _ = app.emit("usage-sync-ended", ());
    let _ = window.close();
}

// ──────────────────────────────────────────────────────────────
// 辅助函数
// ──────────────────────────────────────────────────────────────

/// 解析 DSM_READY:{year}:{month}:{token} 格式的标题
fn parse_title_token(title: &str) -> Option<(String, u32, u32)> {
    let rest = title.strip_prefix("DSM_READY:")?;
    let parts: Vec<&str> = rest.splitn(3, ':').collect();
    if parts.len() >= 3 {
        let year = parts[0].parse::<u32>().ok()?;
        let month = parts[1].parse::<u32>().ok()?;
        let token = parts[2].to_string();
        Some((token, year, month))
    } else {
        None
    }
}

/// 快速验证 token 是否有效
async fn verify_token_before_save(token: &str, month: u32, year: u32) -> bool {
    let (m, y) = if month == 0 || year == 0 {
        let now = chrono::Utc::now();
        (now.format("%m").to_string().parse().unwrap_or(6), now.format("%Y").to_string().parse().unwrap_or(2026))
    } else {
        (month, year)
    };

    match crate::proxy::build_client()
        .get(&format!(
            "https://platform.deepseek.com/api/v0/usage/amount?month={m}&year={y}"
        ))
        .bearer_auth(token)
        .header("x-app-version", "1.0.0")
        .header("Accept", "*/*")
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36",
        )
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r.status().is_success(),
        Err(_) => false,
    }
}

/// 完成捕获：保存 → 通知前端 → 关窗
async fn finish_capture<R: Runtime>(
    app: &AppHandle<R>,
    window: &tauri::WebviewWindow<R>,
    token: String,
) {
    // ① 验证并保存到凭据存储
    if let Err(error) = on_usage_token_captured(token.clone()).await {
        log::warn!("网页登录捕获的 usage_token 无效: {error}");
        let _ = app.emit("usage-token-capture-failed", error);
        let _ = window.close();
        return;
    }

    // ② 后端唯一负责刷新，前端事件只更新交互状态。
    if let Some(scheduler) = app.try_state::<std::sync::Arc<crate::scheduler::Scheduler>>() {
        scheduler
            .refresh_vendor(app.clone(), crate::models::Vendor::Deepseek)
            .await;
    }

    // ③ 通知前端
    let _ = app.emit("usage-token-captured", ());

    // ④ 关闭窗口
    let _ = window.close();
}

// ──────────────────────────────────────────────────────────────
// 公开入口
// ──────────────────────────────────────────────────────────────

pub async fn start_usage_sync_async<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    log::info!("启动 DeepSeek usage_token WebView 同步流程");

    // 清除残留窗口
    if let Some(old) = app.get_webview_window("dsm-usage-sync") {
        log::info!("关闭残留的 dsm-usage-sync 窗口");
        let _ = old.close();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let url = tauri::Url::parse(TARGET_URL).map_err(|e| format!("URL解析失败: {}", e))?;

    log::info!("开始创建 WebView2 窗口（含 token 自动捕获脚本）...");
    let webview = create_webview_async(app.clone(), url, 15).await?;

    // 备援 eval（可能被 CSP 阻止，不影响 initialization_script）
    match webview.eval(&injection_script()) {
        Ok(_) => log::info!("备援 eval 注入成功"),
        Err(e) => log::warn!("备援 eval 注入失败（CSP?）: {}", e),
    }

    let app_handle = app.clone();
    let webview_handle = webview.clone();

    tauri::async_runtime::spawn(async move {
        poll_window_title(webview_handle, app_handle).await;
    });

    Ok(())
}
