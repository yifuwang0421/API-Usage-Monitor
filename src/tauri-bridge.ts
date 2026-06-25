import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { UsageSnapshot, AppConfig, ConfigChange, Vendor } from "./types";

// ===== 调用 Rust 命令 =====

export async function getConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_config");
}

export async function updateConfig(change: ConfigChange): Promise<AppConfig> {
  return invoke<AppConfig>("update_config", { change });
}

/** 仅持久化主页厂商卡片自定义排序（只写文件，不重启调度器/不刷新厂商）。 */
export async function saveVendorOrder(order: Vendor[]): Promise<AppConfig> {
  return invoke<AppConfig>("save_vendor_order", { order });
}

export async function saveApiKey(vendor: Vendor, key: string): Promise<void> {
  await invoke("save_api_key", { vendor, key });
}

export async function deleteApiKey(vendor: Vendor): Promise<void> {
  await invoke("delete_api_key", { vendor });
}

export async function hasApiKey(vendor: Vendor): Promise<boolean> {
  return invoke<boolean>("has_api_key", { vendor });
}

export async function refreshAll(): Promise<void> {
  await invoke("refresh_all");
}

export async function refreshVendor(vendor: Vendor): Promise<void> {
  await invoke("refresh_vendor", { vendor });
}

export async function getAllSnapshots(): Promise<UsageSnapshot[]> {
  return invoke<UsageSnapshot[]>("get_all_snapshots");
}

export async function flushWindowState(): Promise<void> {
  await invoke("flush_window_state");
}

// 检测 OAuth 登录文件是否存在（Anthropic / OpenAI）
export async function checkOauthStatus(): Promise<Record<Vendor, boolean>> {
  return invoke<Record<Vendor, boolean>>("check_oauth_status");
}

// ──────────────────────────────────────────────────────────────
// DeepSeek 用量 Token 同步
// ──────────────────────────────────────────────────────────────

/** 启动 WebView 登录同步（打开 platform.deepseek.com 登录窗口） */
export async function startUsageSync(): Promise<void> {
  console.log('[tauri-bridge] startUsageSync called');
  await invoke("start_usage_sync");
  console.log('[tauri-bridge] invoke returned');
}

/** 手动保存 usage_token（从浏览器控制台粘贴） */
export async function saveUsageToken(token: string): Promise<void> {
  await invoke("save_usage_token", { token });
}

/** 清除 usage_token */
export async function clearUsageToken(): Promise<void> {
  await invoke("clear_usage_token");
}

/** 查询是否已保存 usage_token */
export async function hasUsageToken(): Promise<boolean> {
  return invoke<boolean>("has_usage_token");
}

/** 查询是否已保存 DeepSeek API Key */
export async function hasDeepseekKey(): Promise<boolean> {
  return invoke<boolean>("has_deepseek_key");
}

// ===== 事件监听 =====

export function onUsageUpdate(
  cb: (snapshot: UsageSnapshot) => void
): Promise<UnlistenFn> {
  return listen<UsageSnapshot>("usage-update", (e) => cb(e.payload));
}

/** usage_token 捕获成功 */
export function onUsageTokenCaptured(
  cb: () => void
): Promise<UnlistenFn> {
  return listen("usage-token-captured", () => cb());
}

/** usage_token 同步结束（超时/用户关闭） */
export function onUsageSyncEnded(cb: () => void): Promise<UnlistenFn> {
  return listen("usage-sync-ended", () => cb());
}

export function onUsageTokenCaptureFailed(
  cb: (message: string) => void
): Promise<UnlistenFn> {
  return listen<string>("usage-token-capture-failed", (e) => cb(e.payload));
}
