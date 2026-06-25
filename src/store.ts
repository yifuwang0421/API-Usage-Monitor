import { create } from "zustand";
import type { UsageSnapshot, AppConfig, Vendor } from "./types";
import { VENDOR_ORDER, VENDOR_META, DEFAULT_VENDOR_ORDER } from "./types";

interface StoreState {
  snapshots: Record<string, UsageSnapshot>; // vendor -> snapshot
  config: AppConfig;
  refreshing: boolean;
  view: "dashboard" | "settings";
  /** 主页卡片排序（仅含已启用厂商）；未配置时回退到 DEFAULT_VENDOR_ORDER */
  vendorOrder: Vendor[];

  setSnapshot: (s: UsageSnapshot) => void;
  setSnapshots: (list: UsageSnapshot[]) => void;
  setConfig: (c: AppConfig) => void;
  setVendorOrder: (v: Vendor[]) => void;
  toggleVendor: (v: Vendor, enabled: boolean) => void;
  setMinimaxRegion: (r: "cn" | "global") => void;
  setZaiRegion: (r: "cn" | "global") => void;
  setGlobalInterval: (sec: number) => void;
  setAlertRemainingThreshold: (pct: number) => void;
  setTheme: (t: "dark" | "light" | "system") => void;
  setRefreshing: (b: boolean) => void;
  setView: (v: "dashboard" | "settings") => void;
}

function defaultConfig(): AppConfig {
  const vendors = {} as AppConfig["vendors"];
  for (const v of VENDOR_ORDER) {
    vendors[v] = {
      enabled: v === "anthropic" || v === "openai", // OAuth 类默认开
      minimax_region: v === "minimax" ? "cn" : undefined,
      zai_region: v === "zai" ? "global" : undefined,
      interval_override: 0,
    };
  }
  return {
    vendors,
    global_interval_sec: 300,
    alert_remaining_threshold: 20,
    theme: "dark",
  };
}

export const useStore = create<StoreState>((set) => ({
  snapshots: {},
  config: defaultConfig(),
  refreshing: false,
  view: "dashboard",
  vendorOrder: [...DEFAULT_VENDOR_ORDER],

  setSnapshot: (s) =>
    set((st) => ({ snapshots: { ...st.snapshots, [s.vendor]: s } })),

  setSnapshots: (list) => {
    const map: Record<string, UsageSnapshot> = {};
    for (const s of list) map[s.vendor] = s;
    set({ snapshots: map });
  },

  setConfig: (c) => {
    // 补全新加入的厂商（旧版 config.json 可能没有）
    const vendors = { ...c.vendors };
    for (const v of VENDOR_ORDER) {
      if (!vendors[v]) {
        vendors[v] = {
          enabled: false,
          minimax_region: v === "minimax" ? "cn" : undefined,
          zai_region: v === "zai" ? "global" : undefined,
          interval_override: 0,
        };
      }
    }
    // 解析自定义排序：vendor_order 仅保留仍存在的厂商；缺失或为空则回退默认
    const saved = c.vendor_order?.filter((v) => VENDOR_META[v]);
    set({
      config: {
        ...c,
        alert_remaining_threshold: c.alert_remaining_threshold ?? 20,
        vendors,
      },
      vendorOrder:
        saved && saved.length > 0 ? [...saved] : [...DEFAULT_VENDOR_ORDER],
    });
  },

  setVendorOrder: (v) => set({ vendorOrder: [...v] }),

  toggleVendor: (v, enabled) =>
    set((st) => ({
      config: {
        ...st.config,
        vendors: {
          ...st.config.vendors,
          [v]: { ...st.config.vendors[v], enabled },
        },
      },
    })),

  setMinimaxRegion: (r) =>
    set((st) => ({
      config: {
        ...st.config,
        vendors: {
          ...st.config.vendors,
          minimax: { ...st.config.vendors.minimax, minimax_region: r },
        },
      },
    })),

  setZaiRegion: (r) =>
    set((st) => ({
      config: {
        ...st.config,
        vendors: {
          ...st.config.vendors,
          zai: { ...st.config.vendors.zai, zai_region: r },
        },
      },
    })),

  setGlobalInterval: (sec) =>
    set((st) => ({ config: { ...st.config, global_interval_sec: sec } })),

  setAlertRemainingThreshold: (pct) =>
    set((st) => ({
      config: { ...st.config, alert_remaining_threshold: pct },
    })),

  setTheme: (t) => set((st) => ({ config: { ...st.config, theme: t } })),

  setRefreshing: (b) => set({ refreshing: b }),
  setView: (v) => set({ view: v }),
}));

// 辅助：按自定义顺序取已启用厂商的快照
export function useOrderedSnapshots(): UsageSnapshot[] {
  const snapshots = useStore((s) => s.snapshots);
  const config = useStore((s) => s.config);
  const vendorOrder = useStore((s) => s.vendorOrder);

  const enabled = new Set(VENDOR_ORDER.filter((v) => config.vendors[v]?.enabled));

  // 按 vendorOrder 排列已启用厂商；顺序中未覆盖的已启用厂商按 VENDOR_ORDER 兜底追加
  const ordered: Vendor[] = [];
  const seen = new Set<Vendor>();
  for (const v of vendorOrder) {
    if (enabled.has(v) && !seen.has(v)) {
      ordered.push(v);
      seen.add(v);
    }
  }
  for (const v of VENDOR_ORDER) {
    if (enabled.has(v) && !seen.has(v)) {
      ordered.push(v);
      seen.add(v);
    }
  }

  return ordered.map((v) =>
    snapshots[v] ?? {
      vendor: v,
      label: VENDOR_META[v].label,
      brand_color: VENDOR_META[v].brand_color,
      metrics: [],
      last_updated: 0,
      // OAuth 类厂商（anthropic/openai）靠 CLI 登录态，启用即视为“加载中”
      // 而非“未配置”；API Key 类厂商在首次拉取前显示“未配置”。
      status: VENDOR_META[v].needs_key ? ("not_configured" as const) : ("stale" as const),
    }
  );
}
