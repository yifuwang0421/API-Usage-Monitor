//! 系统代理支持
//!
//! reqwest 的 rustls-tls 后端不读取 Windows 系统代理（WinINET）。
//! 本模块从 Windows 注册表读取系统代理设置，并将其注入到 reqwest Client 中。

use reqwest::Client;
use std::time::Duration;

/// 构建一个支持代理的 reqwest Client
/// 从 Windows 注册表读取系统代理并应用
pub fn build_client() -> Client {
    let (http_proxy, https_proxy) = load_win_proxy();

    let mut builder = reqwest::Client::builder()
        .user_agent("LLMUsageMonitor/0.1")
        .timeout(Duration::from_secs(30));

    if let Some(p) = http_proxy {
        builder = builder.proxy(p);
    }
    if let Some(p) = https_proxy {
        builder = builder.proxy(p);
    }

    builder.build().unwrap_or_else(|_| {
        reqwest::Client::builder()
            .user_agent("LLMUsageMonitor/0.1")
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap()
    })
}

/// 从 Windows 注册表读取系统代理设置，构建 reqwest Proxy
/// 返回 (http_proxy, https_proxy)
#[cfg(windows)]
fn load_win_proxy() -> (Option<reqwest::Proxy>, Option<reqwest::Proxy>) {
    use winreg::enums::*;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(internet_settings) = hkcu.open_subkey(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings",
    ) else {
        return (None, None);
    };

    let proxy_enable: u32 = internet_settings.get_value("ProxyEnable").unwrap_or(0);
    if proxy_enable == 0 {
        return (None, None);
    }

    let proxy_server: String = match internet_settings.get_value("ProxyServer") {
        Ok(s) => s,
        Err(_) => return (None, None),
    };

    if proxy_server.is_empty() {
        return (None, None);
    }

    // 读取旁路列表（用于日志提示）
    let _proxy_override: String = internet_settings
        .get_value("ProxyOverride")
        .unwrap_or_default();

    // 解析代理地址，支持 "http=host:port;https=host:port" 或 "host:port" 格式
    let (http_addr, https_addr) = if proxy_server.contains('=') {
        // 多协议格式：分别提取 http 和 https
        let http_part = proxy_server
            .split(';')
            .find(|p| p.trim_start().starts_with("http="))
            .map(|p| p.trim_start().strip_prefix("http=").unwrap().trim().to_string());
        let https_part = proxy_server
            .split(';')
            .find(|p| p.trim_start().starts_with("https="))
            .map(|p| p.trim_start().strip_prefix("https=").unwrap().trim().to_string());
        (http_part, https_part)
    } else {
        // 统一代理格式
        (Some(proxy_server.clone()), Some(proxy_server.clone()))
    };

    let log_http = http_addr.clone();
    let log_https = https_addr.clone();

    // HTTP 代理用于 HTTP 连接
    let http_proxy = http_addr.and_then(|addr| {
        let url = if addr.starts_with("http://") {
            addr.clone()
        } else {
            format!("http://{}", addr)
        };
        reqwest::Proxy::http(url).ok()
    });

    // HTTPS 代理：用于 HTTPS 连接（通过 HTTP CONNECT 隧道）
    let https_proxy = https_addr.and_then(|addr| {
        let url = if addr.starts_with("http://") || addr.starts_with("socks5://") {
            addr.clone()
        } else {
            format!("http://{}", addr)
        };
        reqwest::Proxy::https(url).ok()
    });

    if http_proxy.is_some() || https_proxy.is_some() {
        log::info!(
            "proxy: 已加载系统代理 HTTP={} HTTPS={}",
            log_http.as_deref().unwrap_or("N/A"),
            log_https.as_deref().unwrap_or("N/A")
        );
    }

    (http_proxy, https_proxy)
}

#[cfg(not(windows))]
fn load_win_proxy() -> (Option<reqwest::Proxy>, Option<reqwest::Proxy>) {
    (None, None)
}
