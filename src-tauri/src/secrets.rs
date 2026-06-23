//! API key 加密存储
//!
//! 历史：用 `keyring` crate（Windows Credential Manager 后端），但 keyring 3.x 在 Windows 上
//! 有 stale handle bug：set_password 表面成功但实际没写。
//!
//! 当前方案：用 Windows DPAPI（`CryptProtectData`）加密后落盘。
//! - DPAPI 用当前 Windows 用户登录态派生密钥；同用户登录态下能解，其他用户/机器不能解。
//! - 文件位置：%APPDATA%\LLMUsageMonitor\secrets.enc
//! - 文件格式：magic(8) + payload_len(u32 LE) + DPAPI ciphertext
//!
//! 仅 Windows（用 `#[cfg(windows)]` 隔离），其它平台 fall back 到 `Result::Err`。

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

use crate::models::Vendor;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
#[cfg(windows)]
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};

const SECRETS_FILE: &str = "secrets.enc";
const FILE_MAGIC: &[u8; 8] = b"LLMUMSEC";

fn secrets_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("LLMUsageMonitor");
    fs::create_dir_all(&dir).ok();
    dir.join(SECRETS_FILE)
}

// ============================================================
// Windows DPAPI 实现
// ============================================================

#[cfg(windows)]
mod dpapi {
    use super::*;

    /// DPAPI flags = 0：仅当前用户登录态可解（同 Credentials 标志位）
    const FLAGS: u32 = 0;

    /// DPAPI 加密：明文 → 密文（bytes）
    pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let mut input = CRYPT_INTEGER_BLOB {
                cbData: plaintext.len() as u32,
                pbData: plaintext.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };

            let ok = CryptProtectData(
                &mut input,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                FLAGS,
                &mut output,
            );
            if ok == 0 {
                return Err(format!(
                    "CryptProtectData 失败，GetLastError = {}",
                    windows_sys::Win32::Foundation::GetLastError()
                ));
            }

            // 拷贝 output 到 Vec，然后 LocalFree 释放
            let ptr = output.pbData;
            let len = output.cbData as usize;
            let mut buf = vec![0u8; len];
            std::ptr::copy_nonoverlapping(ptr, buf.as_mut_ptr(), len);
            LocalFree(ptr as HLOCAL);
            Ok(buf)
        }
    }

    /// DPAPI 解密：密文 → 明文
    pub fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let mut input = CRYPT_INTEGER_BLOB {
                cbData: ciphertext.len() as u32,
                pbData: ciphertext.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };

            let ok = CryptUnprotectData(
                &mut input,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                FLAGS,
                &mut output,
            );
            if ok == 0 {
                return Err(format!(
                    "CryptUnprotectData 失败，GetLastError = {}",
                    windows_sys::Win32::Foundation::GetLastError()
                ));
            }

            let ptr = output.pbData;
            let len = output.cbData as usize;
            let mut buf = vec![0u8; len];
            std::ptr::copy_nonoverlapping(ptr, buf.as_mut_ptr(), len);
            LocalFree(ptr as HLOCAL);
            Ok(buf)
        }
    }
}

// ============================================================
// 文件读写 + 加解密编排
// ============================================================

fn read_all() -> HashMap<Vendor, String> {
    let path = secrets_path();
    let Ok(mut f) = fs::File::open(&path) else {
        return HashMap::new();
    };

    let mut header = [0u8; 12];
    if f.read_exact(&mut header).is_err() {
        return HashMap::new();
    }
    if &header[..8] != FILE_MAGIC {
        log::warn!("secrets: 文件 magic 不匹配，按空处理");
        return HashMap::new();
    }
    let payload_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    if payload_len == 0 || payload_len > 16 * 1024 * 1024 {
        log::warn!("secrets: payload_len={payload_len} 异常，按空处理");
        return HashMap::new();
    }

    let mut ciphertext = vec![0u8; payload_len as usize];
    if f.read_exact(&mut ciphertext).is_err() {
        log::warn!("secrets: 读取密文失败");
        return HashMap::new();
    }

    #[cfg(windows)]
    let plaintext = match dpapi::unprotect(&ciphertext) {
        Ok(p) => p,
        Err(e) => {
            log::error!("secrets: DPAPI 解密失败: {e}");
            return HashMap::new();
        }
    };

    #[cfg(not(windows))]
    let plaintext = {
        log::warn!("secrets: 非 Windows 平台，DPAPI 不可用");
        return HashMap::new();
    };

    match serde_json::from_slice::<HashMap<Vendor, String>>(&plaintext) {
        Ok(m) => m,
        Err(e) => {
            log::error!("secrets: JSON 解析失败: {e}");
            HashMap::new()
        }
    }
}

fn write_all(map: &HashMap<Vendor, String>) -> Result<(), String> {
    let plaintext =
        serde_json::to_vec(map).map_err(|e| format!("序列化失败: {e}"))?;

    #[cfg(windows)]
    let ciphertext = dpapi::protect(&plaintext)?;

    #[cfg(not(windows))]
    {
        let _ = plaintext;
        return Err("DPAPI 仅在 Windows 可用".into());
    }

    let mut bytes = Vec::with_capacity(12 + ciphertext.len());
    bytes.extend_from_slice(FILE_MAGIC);
    bytes.extend_from_slice(&(ciphertext.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&ciphertext);

    let path = secrets_path();
    let tmp = path.with_extension("enc.tmp");
    {
        let mut f = fs::File::create(&tmp)
            .map_err(|e| format!("无法创建临时文件 {}: {e}", tmp.display()))?;
        f.write_all(&bytes)
            .map_err(|e| format!("写入临时文件失败: {e}"))?;
        f.sync_all().ok();
    }
    fs::rename(&tmp, &path).map_err(|e| format!("重命名失败: {e}"))?;
    Ok(())
}

// ============================================================
// 对外 API（与 keyring crate 兼容的签名）
// ============================================================

fn log_loaded(map: &HashMap<Vendor, String>) {
    if map.is_empty() {
        log::debug!("secrets: 存储为空");
    } else {
        let keys: Vec<String> = map.keys().map(|v| format!("{v:?}")).collect();
        log::info!("secrets: 已加载 {} 条: [{}]", map.len(), keys.join(", "));
    }
}

/// 读取 API key
pub fn load_key(v: Vendor) -> Option<String> {
    let map = read_all();
    log_loaded(&map);
    map.get(&v).cloned()
}

/// 保存 API key
pub fn save_key(v: Vendor, key: &str) -> Result<(), String> {
    let user = format!("{v:?}");
    log::info!("save_key: vendor={user} key_len={}", key.len());

    let mut map = read_all();
    map.insert(v, key.to_string());
    write_all(&map)?;
    log::info!("save_key: vendor={user} 已加密写入");

    // 写后立即读回验证
    let verify = load_key(v);
    match verify {
        Some(s) if s == key => {
            log::info!("save_key: vendor={user} 写后读回一致 (len={})", s.len());
            Ok(())
        }
        Some(other) => {
            log::error!(
                "save_key: vendor={user} 写后读回不一致: expected_len={} actual_len={}",
                key.len(),
                other.len()
            );
            Err("加密文件读回不一致".into())
        }
        None => {
            log::error!("save_key: vendor={user} 写后读回 None");
            Err("加密文件读不到".into())
        }
    }
}

/// 删除 API key
pub fn delete_key(v: Vendor) -> Result<(), String> {
    let user = format!("{v:?}");
    let mut map = read_all();
    if map.remove(&v).is_some() {
        write_all(&map)?;
        log::info!("delete_key: vendor={user} 已从加密文件删除");
    } else {
        log::info!("delete_key: vendor={user} 不存在，跳过");
    }
    Ok(())
}

/// 是否已保存 key
pub fn has_key(v: Vendor) -> bool {
    load_key(v).is_some()
}

// ============================================================
// DeepSeek 用量 API token（来自 platform.deepseek.com 网页登录态，
// 不同于 API Key，不能用同一个 DPAPI store（因为 Vendor 类型不同）
// ============================================================

const USAGE_TOKEN_FILE: &str = "deepseek_usage_token.enc";

fn usage_token_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("LLMUsageMonitor");
    fs::create_dir_all(&dir).ok();
    dir.join(USAGE_TOKEN_FILE)
}

/// 读取 DeepSeek 用量 API token（platform.deepseek.com 登录态）
pub fn load_usage_token() -> Option<String> {
    let path = usage_token_path();
    let ciphertext = fs::read(&path).ok()?;
    if ciphertext.is_empty() {
        return None;
    }
    #[cfg(windows)]
    match dpapi::unprotect(&ciphertext) {
        Ok(p) => String::from_utf8(p).ok(),
        Err(e) => {
            log::error!("load_usage_token: DPAPI 解密失败: {e}");
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 保存 DeepSeek 用量 API token
pub fn save_usage_token(token: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let ciphertext = dpapi::protect(token.as_bytes())?;
        let path = usage_token_path();
        fs::write(&path, ciphertext).map_err(|e| format!("写文件失败: {e}"))?;
        log::info!("save_usage_token: 已加密写入");
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("DPAPI 仅在 Windows 可用".into())
    }
}

/// 删除 DeepSeek 用量 API token
pub fn clear_usage_token() {
    let path = usage_token_path();
    let _ = fs::remove_file(path);
    log::info!("clear_usage_token: 已删除");
}

/// 是否已保存 DeepSeek 用量 token
pub fn has_usage_token() -> bool {
    load_usage_token().is_some()
}

#[allow(dead_code)]
pub fn get_credential(v: Vendor) -> Option<String> {
    if v.needs_key() {
        load_key(v)
    } else {
        None
    }
}