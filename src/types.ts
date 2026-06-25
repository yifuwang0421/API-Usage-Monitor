// 前后端共享的数据契约（与 Rust models.rs 对应）

export type Vendor =
  | "anthropic"
  | "openai"
  | "openrouter"
  | "deepseek"
  | "zai"
  | "minimax"
  | "kimi"
  | "gemini"
  | "copilot";

export type Status = "ok" | "stale" | "error" | "not_configured";

// 指标的展示类型
export type MetricKind =
  | { type: "percentage"; used_pct: number } // 0-100，环形进度
  | { type: "amount"; used: number; limit: number; unit: string } // 已用/上限（如 token 数）
  | { type: "balance"; amount: number; currency: string }; // 余额（货币）

export interface Metric {
  key: string; // "session_5h" / "balance" / "weekly" ...
  display_name: string; // "5小时会话" / "余额" / "本周"
  kind: MetricKind;
  resets_at: number | null; // unix 秒
  trend: number[]; // 历史快照序列
  /** 用量类别: balance | cost | requests | tokens | prompt_tokens | response_tokens | cache_hit */
  category?: string;
}

export interface UsageSnapshot {
  vendor: Vendor;
  label: string;
  brand_color: string;
  metrics: Metric[];
  last_updated: number; // unix 秒
  status: Status;
  error?: string;
  /** DeepSeek 专属：每日用量明细（前端柱状图） */
  dailyUsage?: DailyUsage[];
  /** DeepSeek 专属：按模型用量汇总 */
  modelUsage?: ModelUsageSummary[];
}

/** 每日用量明细（柱状图数据） */
export interface DailyUsage {
  date: string; // "2026-06-19"
  flashTokens: number;
  flashCacheHit: number;
  flashCacheMiss: number;
  flashResponse: number;
  proTokens: number;
  proCacheHit: number;
  proCacheMiss: number;
  proResponse: number;
  totalTokens: number;
  totalCost: number;
}

/** 模型用量汇总 */
export interface ModelUsageSummary {
  key: string; // "flash" | "pro"
  name: string; // "V4 Flash" | "V4 Pro"
  totalTokens: number;
  requestCount: number;
  cacheHitTokens: number;
  cacheMissTokens: number;
  responseTokens: number;
  cost: number;
}

// 厂商配置（前端设置面板；api_key 不进 store，由 SettingsPanel 用本地 state 管理）
export interface VendorConfig {
  enabled: boolean;
  // MiniMax 国内/海外域名选择
  minimax_region?: "cn" | "global";
  // 智谱国内 / Z.AI 海外平台选择（两端账号与 API Key 不互通）
  zai_region?: "cn" | "global";
  // 自定义刷新间隔（秒），0 表示用全局默认
  interval_override?: number;
}

export interface AppConfig {
  vendors: Record<Vendor, VendorConfig>;
  global_interval_sec: number; // 默认 300
  alert_remaining_threshold: number; // 剩余额度提醒阈值，默认 20%
  theme: "dark" | "light" | "system";
  /** 主页厂商卡片自定义排序（仅含已启用厂商）；缺省时用 VENDOR_ORDER */
  vendor_order?: Vendor[];
}

export type ConfigChange =
  | { type: "theme"; value: "dark" | "light" | "system" }
  | { type: "global_interval"; value: number }
  | { type: "alert_remaining_threshold"; value: number }
  | { type: "vendor_enabled"; vendor: Vendor; enabled: boolean }
  | { type: "minimax_region"; value: "cn" | "global" }
  | { type: "zai_region"; value: "cn" | "global" };

export const VENDOR_META: Record<
  Vendor,
  { label: string; brand_color: string; logo: string; needs_key: boolean; key_hint?: string; experimental?: boolean }
> = {
  anthropic: { label: "Claude", brand_color: "#D97757", logo: "claude", needs_key: false, key_hint: "读取 Claude Code CLI 登录态（~/.claude/.credentials.json）" },
  openai: { label: "OpenAI Codex", brand_color: "#10A37F", logo: "openai", needs_key: false, key_hint: "读取 Codex CLI 登录态（~/.codex/auth.json）" },
  openrouter: { label: "OpenRouter", brand_color: "#8B5CF6", logo: "openrouter", needs_key: true, key_hint: "需 Management Key（sk-or-v1-...，创建时勾选 Management Key）才能查看每日用量" },
  deepseek: { label: "DeepSeek", brand_color: "#4D6BFE", logo: "deepseek", needs_key: true, key_hint: "API Key (sk-...) + 平台登录态（用量 Token）" },
  zai: { label: "Z.AI (GLM)", brand_color: "#5B6CFF", logo: "zai", needs_key: true, key_hint: "国内 / 海外平台 Key 不通用", experimental: true },
  minimax: { label: "MiniMax", brand_color: "#FF4D4F", logo: "minimax", needs_key: true, key_hint: "国内 / 海外域名可配" },
  kimi: { label: "Kimi", brand_color: "#1A1A1A", logo: "kimi", needs_key: true, key_hint: "Kimi Coding Plan Key（sk-kimi-...）" },
  gemini: { label: "Gemini", brand_color: "#4DB6AC", logo: "gemini", needs_key: false, key_hint: "读取 Gemini CLI 登录态（运行 gemini 完成 Google 账号授权）" },
  copilot: { label: "GitHub Copilot", brand_color: "#238636", logo: "copilot", needs_key: true, key_hint: "GitHub PAT with copilot:status 权限" },
};

export const VENDOR_ORDER: Vendor[] = [
  "openai",
  "anthropic",
  "gemini",
  "openrouter",
  "deepseek",
  "zai",
  "kimi",
  "minimax",
];

/** 默认厂商顺序（VENDOR_ORDER 的独立副本），供“重置默认”使用。 */
export const DEFAULT_VENDOR_ORDER: Vendor[] = [...VENDOR_ORDER];
