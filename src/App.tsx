import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useStore, useOrderedSnapshots } from "./store";
import { useResolvedTheme, applyTheme } from "./theme";
import { VendorCard } from "./components/VendorCard";
import { SettingsPanel } from "./components/SettingsPanel";
import { SortModal } from "./components/SortModal";
import { ArrowUpDown } from "lucide-react";
import {
  getConfig,
  getAllSnapshots,
  flushWindowState,
  refreshAll,
  onUsageUpdate,
  onUsageTokenCaptured,
  onUsageSyncEnded,
} from "./tauri-bridge";
import "./styles/app.css";

async function closeWindow() {
  try {
    await flushWindowState();
  } catch (error) {
    console.error("flushWindowState failed:", error);
  }
  await getCurrentWindow().hide();
}
async function minimizeWindow() {
  await getCurrentWindow().minimize();
}

function Dashboard() {
  const snapshots = useOrderedSnapshots();
  const refreshing = useStore((s) => s.refreshing);
  const setRefreshing = useStore((s) => s.setRefreshing);
  const setView = useStore((s) => s.setView);
  const theme = useStore((s) => s.config.theme);
  const [sortOpen, setSortOpen] = useState(false);
  const sortTriggerRef = useRef<HTMLButtonElement>(null);

  const resolved = useResolvedTheme(theme);
  useEffect(() => {
    applyTheme(resolved);
  }, [resolved]);

  // 订阅实时更新的逻辑已提到 App 顶层，确保任意 view 下都能收到快照事件。

  // 订阅 DeepSeek 用量 Token 同步事件
  useEffect(() => {
    const unCaptured = onUsageTokenCaptured(() => {
      // 后端已验证、保存并完成一次 DeepSeek 刷新；前端无需重复请求。
      console.log('[App] usage-token-captured');
    });
    const unEnded = onUsageSyncEnded(() => {
      // 同步结束（超时/窗口关闭），不做特别处理
      console.log('[App] usage-sync-ended');
    });
    return () => {
      unCaptured.then((f) => f());
      unEnded.then((f) => f());
    };
  }, []);

  async function handleRefresh() {
    setRefreshing(true);
    try {
      await refreshAll();
    } finally {
      setRefreshing(false);
    }
  }

  const okCount = snapshots.filter((s) => s.status === "ok").length;
  const errCount = snapshots.filter(
    (s) =>
      s.status === "error" ||
      s.status === "stale" ||
      s.status === "not_configured"
  ).length;
  const lastTs = snapshots
    .map((s) => s.last_updated)
    .filter(Boolean)
    .sort()
    .pop();

  return (
    <div className="dashboard">
      <div className="titlebar" data-tauri-drag-region>
        <div className="titlebar-title">API 用量监控</div>
        <div className="titlebar-btns">
          <button className="win-btn" onClick={() => setView("settings")} title="设置" aria-label="设置">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>
            </svg>
          </button>
          <button className="win-btn" onClick={handleRefresh} disabled={refreshing} title="刷新" aria-label="刷新">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" className={refreshing ? "spin" : ""}>
              <polyline points="23 4 23 10 17 10"/><polyline points="1 20 1 14 7 14"/>
              <path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"/>
            </svg>
          </button>
          <button className="win-btn" onClick={minimizeWindow} title="最小化" aria-label="最小化">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <line x1="5" y1="12" x2="19" y2="12"/>
            </svg>
          </button>
          <button className="win-btn close" onClick={closeWindow} title="关闭" aria-label="关闭">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>
            </svg>
          </button>
        </div>
      </div>

      <div className="dashboard-body">
        <div className="topbar">
          <div className="topbar-stats">
            <span className="stat">
              <i className="dot ok" /> {okCount} 正常
            </span>
            {errCount > 0 && (
              <span className="stat">
                <i className="dot err" /> {errCount} 待处理
              </span>
            )}
            <span className="stat mono">
              {lastTs
                ? "更新于 " +
                  new Date(lastTs * 1000).toLocaleTimeString("zh-CN", {
                    hour: "2-digit",
                    minute: "2-digit",
                  })
                : ""}
            </span>
          </div>
          <div className="topbar-actions">
            <button
              className="sort-btn"
              ref={sortTriggerRef}
              onClick={() => setSortOpen(true)}
              title="自定义排序"
              aria-label="自定义排序"
              disabled={snapshots.length === 0}
            >
              <ArrowUpDown size={14} />
            </button>
          </div>
        </div>

        <div className="cards-grid">
          {snapshots.length === 0 ? (
            <div className="empty-state">
              <svg className="empty-icon" width="36" height="36" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" style={{opacity:0.4}}>
                <rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="9" y1="21" x2="9" y2="9"/>
              </svg>
              <div>尚未启用任何厂商</div>
              <button className="btn-primary" onClick={() => setView("settings")}>
                去配置
              </button>
            </div>
          ) : (
            snapshots.map((s) => <VendorCard key={s.vendor} snapshot={s} />)
          )}
        </div>
      </div>

      <SortModal
        open={sortOpen}
        onClose={() => setSortOpen(false)}
        triggerRef={sortTriggerRef}
      />
    </div>
  );
}

export default function App() {
  const view = useStore((s) => s.view);
  const setSnapshots = useStore((s) => s.setSnapshots);
  const setSnapshot = useStore((s) => s.setSnapshot);
  const setConfig = useStore((s) => s.setConfig);
  const theme = useStore((s) => s.config.theme);

  const resolved = useResolvedTheme(theme);
  useEffect(() => {
    applyTheme(resolved);
  }, [resolved]);

  // 订阅实时更新（提到 App 顶层，确保设置页期间也能收到快照，避免事件丢失）
  useEffect(() => {
    const un = onUsageUpdate((s) => {
      console.log('[usage-update]', s.vendor, 'status=', s.status, 'metrics=', s.metrics.length, 'err=', s.error);
      setSnapshot(s);
    });
    return () => {
      un.then((f) => f());
    };
  }, [setSnapshot]);

  // 初始化：加载配置与快照
  useEffect(() => {
    (async () => {
      try {
        const cfg = await getConfig();
        setConfig(cfg);
      } catch {
        /* 后端尚未就绪时忽略 */
      }
      try {
        const snaps = await getAllSnapshots();
        setSnapshots(snaps);
      } catch {
        /* ignore */
      }
    })();
  }, [setConfig, setSnapshots]);

  // 从设置页切回主页时重新拉取快照：
  // 设置页期间 Dashboard 未挂载，usage-update 事件订阅不存在，
  // 后端推送的快照（如新启用厂商的首次拉取）会丢失，导致主页显示“未配置”。
  useEffect(() => {
    if (view !== "dashboard") return;
    (async () => {
      try {
        const snaps = await getAllSnapshots();
        setSnapshots(snaps);
      } catch {
        /* ignore */
      }
    })();
  }, [view, setSnapshots]);

  return (
    <div className="app-shell">
      {view === "dashboard" ? <Dashboard /> : <SettingsPanel />}
    </div>
  );
}
