import { useState, useEffect, useRef } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useStore } from "../store";
import { VENDOR_ORDER, VENDOR_META } from "../types";
import type { ConfigChange, Vendor } from "../types";
import { Logo } from "./Logo";
import { Eye, EyeOff, Info } from "lucide-react";
import {
  saveApiKey,
  deleteApiKey,
  hasApiKey,
  getConfig,
  flushWindowState,
  updateConfig,
  checkOauthStatus,
  startUsageSync,
  saveUsageToken,
  clearUsageToken,
  hasUsageToken,
  onUsageTokenCaptured,
  onUsageTokenCaptureFailed,
  onUsageSyncEnded,
} from "../tauri-bridge";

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

export function SettingsPanel() {
  const config = useStore((s) => s.config);
  const view = useStore((s) => s.view);
  const toggleVendor = useStore((s) => s.toggleVendor);
  const setMinimaxRegion = useStore((s) => s.setMinimaxRegion);
  const setZaiRegion = useStore((s) => s.setZaiRegion);
  const setGlobalInterval = useStore((s) => s.setGlobalInterval);
  const setAlertRemainingThreshold = useStore(
    (s) => s.setAlertRemainingThreshold
  );
  const setTheme = useStore((s) => s.setTheme);
  const setConfig = useStore((s) => s.setConfig);
  const setView = useStore((s) => s.setView);

  const [inputVals, setInputVals] = useState<Record<Vendor, string>>({} as Record<Vendor, string>);
  const [keyState, setKeyState] = useState<Record<string, boolean>>({});
  const [keyVisible, setKeyVisible] = useState<Record<string, boolean>>({});
  const [editingKey, setEditingKey] = useState<Record<string, boolean>>({});
  const [oauth, setOauth] = useState<Record<string, boolean>>({});
  const [savedFlash, setSavedFlash] = useState(false);
  const [hasUsageTok, setHasUsageTok] = useState(false);
  const [usageTokenInput, setUsageTokenInput] = useState("");
  const [syncLoading, setSyncLoading] = useState(false);
  const [syncStatus, setSyncStatus] = useState("");
  const [savingKey, setSavingKey] = useState<Record<string, boolean>>({});
  const [tokenSaving, setTokenSaving] = useState(false);
  const [configSaveState, setConfigSaveState] = useState<
    "idle" | "saving" | "saved" | "error"
  >("idle");
  const [configSaveError, setConfigSaveError] = useState("");
  const saveQueueRef = useRef<Promise<void>>(Promise.resolve());
  const saveVersionRef = useRef(0);
  const lastConfigChangeRef = useRef<ConfigChange | null>(null);

  useEffect(() => {
    if (view !== "settings") return;
    (async () => {
      const st: Record<string, boolean> = {};
      for (const v of VENDOR_ORDER) {
        if (VENDOR_META[v].needs_key) {
          st[v] = await hasApiKey(v);
        }
      }
      setKeyState(st);
      setOauth(await checkOauthStatus());
      setHasUsageTok(await hasUsageToken());
    })();
  }, [view]);

  useEffect(() => {
    const unCaptured = onUsageTokenCaptured(() => {
      setHasUsageTok(true);
      setSyncLoading(false);
      setSyncStatus("同步成功");
    });
    const unEnded = onUsageSyncEnded(() => {
      setSyncLoading(false);
      setSyncStatus((status) => status || "同步窗口已关闭");
    });
    const unFailed = onUsageTokenCaptureFailed((message) => {
      setSyncLoading(false);
      setSyncStatus(`同步失败：${message}`);
    });
    return () => {
      unCaptured.then((f) => f());
      unEnded.then((f) => f());
      unFailed.then((f) => f());
    };
  }, []);

  function persistConfig(change: ConfigChange) {
    lastConfigChangeRef.current = change;
    const version = ++saveVersionRef.current;
    setConfigSaveState("saving");
    setConfigSaveError("");
    saveQueueRef.current = saveQueueRef.current
      .catch(() => undefined)
      .then(async () => {
        try {
          const saved = await updateConfig(change);
          if (version === saveVersionRef.current) {
            setConfig(saved);
            setConfigSaveState("saved");
          }
        } catch (error) {
          const message = error instanceof Error ? error.message : String(error);
          try {
            setConfig(await getConfig());
          } catch {
            // 保留当前乐观状态；错误提示提供重试信号。
          }
          if (version === saveVersionRef.current) {
            setConfigSaveState("error");
            setConfigSaveError(message);
          }
        }
      });
  }

  async function handleSaveKey(v: Vendor) {
    const val = inputVals[v]?.trim();
    if (!val || savingKey[v]) return;
    setSavingKey((state) => ({ ...state, [v]: true }));
    try {
      await saveApiKey(v, val);
      setKeyState((s) => ({ ...s, [v]: true }));
      setInputVals((s) => ({ ...s, [v]: "" }));
      setEditingKey((s) => ({ ...s, [v]: false }));
      setKeyVisible((s) => ({ ...s, [v]: false }));
      flash();
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      alert(`保存失败：${msg}\n\n请检查 %APPDATA%\\LLMUsageMonitor\\app.log 中的详细错误。`);
      console.error("saveApiKey failed:", e);
    } finally {
      setSavingKey((state) => ({ ...state, [v]: false }));
    }
  }

  async function handleDeleteKey(v: Vendor) {
    if (savingKey[v]) return;
    setSavingKey((state) => ({ ...state, [v]: true }));
    try {
      await deleteApiKey(v);
      setKeyState((s) => { const n = { ...s }; delete n[v]; return n; });
      setInputVals((s) => { const n = { ...s }; delete n[v]; return n; });
      setKeyVisible((s) => { const n = { ...s }; delete n[v]; return n; });
      setEditingKey((s) => { const n = { ...s }; delete n[v]; return n; });
      flash();
    } finally {
      setSavingKey((state) => ({ ...state, [v]: false }));
    }
  }

  async function handleStartUsageSync() {
    setSyncLoading(true);
    setSyncStatus("正在打开登录窗口...");
    try {
      await startUsageSync();
      setSyncStatus("窗口已打开，请在窗口中完成登录");
    } catch (e) {
      console.error("[SettingsPanel] startUsageSync failed:", e);
      setSyncStatus(`启动失败: ${e}`);
    } finally {
      setTimeout(() => setSyncLoading(false), 3000);
    }
  }

  async function handleSaveUsageToken() {
    const token = usageTokenInput.trim();
    if (!token || tokenSaving) return;
    setTokenSaving(true);
    try {
      await saveUsageToken(token);
      setHasUsageTok(true);
      setUsageTokenInput("");
      flash();
    } catch (e) {
      alert(`保存失败: ${e}`);
    } finally {
      setTokenSaving(false);
    }
  }

  async function handleClearUsageToken() {
    await clearUsageToken();
    setHasUsageTok(false);
    flash();
  }

  function handleThemeChange(t: "dark" | "light" | "system") {
    setTheme(t);
    persistConfig({ type: "theme", value: t });
  }

  function flash() {
    setSavedFlash(true);
    setTimeout(() => setSavedFlash(false), 1200);
  }

  function handleToggleVendor(v: Vendor, enabled: boolean) {
    toggleVendor(v, enabled);
    persistConfig({ type: "vendor_enabled", vendor: v, enabled });
  }

  function cancelKeyEdit(v: Vendor) {
    setEditingKey((state) => ({ ...state, [v]: false }));
    setInputVals((state) => ({ ...state, [v]: "" }));
    setKeyVisible((state) => ({ ...state, [v]: false }));
  }

  return (
    <div className="settings">
      <div className="titlebar" data-tauri-drag-region>
        <div className="titlebar-title">设置</div>
        <div className="titlebar-btns">
          <button className="win-btn" onClick={() => setView("dashboard")} title="返回" aria-label="返回">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="15 18 9 12 15 6"/>
            </svg>
          </button>
          <button className="win-btn" onClick={minimizeWindow} title="最小化" aria-label="最小化">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <line x1="5" y1="12" x2="19" y2="12"/>
            </svg>
          </button>
          <button className="win-btn close" onClick={closeWindow} title="关闭" aria-label="关闭">
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round">
              <line x1="18" y1="6" x2="6" y2="18"/>
              <line x1="6" y1="6" x2="18" y2="18"/>
            </svg>
          </button>
        </div>
      </div>

      <div className="settings-body">
        <div className="settings-head">
          <h2>设置</h2>
          {configSaveState === "error" ? (
            <button
              className="settings-save-state error"
              type="button"
              title={configSaveError}
              onClick={() => {
                if (lastConfigChangeRef.current) {
                  persistConfig(lastConfigChangeRef.current);
                }
              }}
            >
              保存失败，重试
            </button>
          ) : (
            <div className={`settings-save-state ${configSaveState}`} role="status">
              {configSaveState === "saving" && "保存中…"}
              {configSaveState === "saved" && "已保存"}
            </div>
          )}
        </div>

        <div className="setting-section">
          <div className="section-title">通用</div>
          <div className="setting-row">
            <label>刷新间隔</label>
            <select
              value={config.global_interval_sec}
              onChange={(e) => {
                const value = Number(e.target.value);
                setGlobalInterval(value);
                persistConfig({ type: "global_interval", value });
              }}
            >
              <option value={120}>2 分钟</option>
              <option value={300}>5 分钟（推荐）</option>
              <option value={600}>10 分钟</option>
              <option value={1800}>30 分钟</option>
            </select>
          </div>
          <div className="setting-row">
            <label>主题</label>
            <select value={config.theme} onChange={(e) => handleThemeChange(e.target.value as "dark" | "light" | "system")}>
              <option value="dark">深色</option>
              <option value="light">浅色</option>
              <option value="system">跟随系统</option>
            </select>
          </div>
          <div className="setting-row">
            <label htmlFor="alert-threshold">剩余额度提醒</label>
            <select
              id="alert-threshold"
              value={config.alert_remaining_threshold}
              onChange={(event) => {
                const value = Number(event.target.value);
                setAlertRemainingThreshold(value);
                persistConfig({
                  type: "alert_remaining_threshold",
                  value,
                });
              }}
            >
              <option value={25}>25%</option>
              <option value={20}>20%</option>
              <option value={15}>15%</option>
              <option value={10}>10%</option>
            </select>
          </div>
        </div>

        <div className="setting-section">
          <div className="section-title">厂商</div>
          {VENDOR_ORDER.map((v) => {
            const meta = VENDOR_META[v];
            const vc = config.vendors[v];
            return (
              <div className="vendor-setting" key={v}>
                <div className="vs-head">
                  <div className="vs-brand">
                    <span style={{ ["--logo-color" as string]: meta.brand_color }}>
                      <Logo vendor={v} size={22} />
                    </span>
                    <span className="vs-label">{meta.label}</span>
                    {meta.experimental && <span className="badge-exp">实验</span>}
                  </div>
                  <label className="switch">
                    <input
                      type="checkbox"
                      checked={vc.enabled}
                      onChange={(e) => handleToggleVendor(v, e.target.checked)}
                    />
                    <span className="slider" />
                  </label>
                </div>

                {vc.enabled && (
                  <div className="vs-body">
                    {meta.needs_key ? (
                      <div className="key-row">
                        {keyState[v] && !editingKey[v] ? (
                          <>
                            <div className="key-row-input-wrap">
                              <input
                                type="text"
                                value="••••••••••••"
                                readOnly
                                aria-label={`${meta.label} API Key 已保存`}
                              />
                            </div>
                            <button
                              className="btn-mini"
                              onClick={() => {
                                setEditingKey((s) => ({ ...s, [v]: true }));
                                setInputVals((s) => ({ ...s, [v]: "" }));
                                setKeyVisible((s) => ({ ...s, [v]: false }));
                              }}
                            >
                              修改
                            </button>
                            <button
                              className="btn-mini danger"
                              onClick={() => handleDeleteKey(v)}
                              disabled={savingKey[v]}
                            >
                              {savingKey[v] ? "处理中…" : "清除"}
                            </button>
                          </>
                        ) : (
                          <>
                            <div className="key-row-input-wrap">
                              <input
                                type={keyVisible[v] ? "text" : "password"}
                                placeholder={meta.key_hint}
                                value={inputVals[v] ?? ""}
                                onChange={(e) => setInputVals((s) => ({ ...s, [v]: e.target.value }))}
                                onKeyDown={(event) => {
                                  if (event.key === "Enter") {
                                    event.preventDefault();
                                    void handleSaveKey(v);
                                  } else if (event.key === "Escape" && keyState[v]) {
                                    event.preventDefault();
                                    cancelKeyEdit(v);
                                  }
                                }}
                              />
                              {inputVals[v] && (
                                <button
                                  className="eye-btn"
                                  onClick={() => setKeyVisible((s) => ({ ...s, [v]: !s[v] }))}
                                >
                                  {keyVisible[v] ? <EyeOff size={14} /> : <Eye size={14} />}
                                </button>
                              )}
                            </div>
                            <button
                              className="btn-mini"
                              onClick={() => handleSaveKey(v)}
                              disabled={!inputVals[v]?.trim() || savingKey[v]}
                            >
                              {savingKey[v] ? "保存中…" : "存入"}
                            </button>
                            {keyState[v] && (
                              <button
                                className="btn-mini"
                                onClick={() => {
                                  cancelKeyEdit(v);
                                }}
                                disabled={savingKey[v]}
                              >
                                取消
                              </button>
                            )}
                          </>
                        )}
                        {keyState[v] && !editingKey[v] && <span className="key-ok">已保存</span>}
                      </div>
                    ) : (
                      <div className="oauth-hint">
                        {oauth[v] ? (
                          <span className="oauth-ok">
                            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" style={{display:"inline",marginRight:4,verticalAlign:"middle"}}>
                              <polyline points="20 6 9 17 4 12"/>
                            </svg>
                            已检测到 CLI 登录态
                          </span>
                        ) : (
                          <span className="oauth-warn">
                            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" style={{display:"inline",marginRight:4,verticalAlign:"middle"}}>
                              <path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/>
                              <line x1="12" y1="9" x2="12" y2="13"/>
                              <line x1="12" y1="17" x2="12.01" y2="17"/>
                            </svg>
                            未检测到登录文件
                          </span>
                        )}
                      </div>
                    )}

                    {v === "minimax" && (
                      <div className="setting-row inline">
                        <label>区域</label>
                        <select
                          value={vc.minimax_region ?? "cn"}
                          onChange={(e) => {
                            const value = e.target.value as "cn" | "global";
                            setMinimaxRegion(value);
                            persistConfig({ type: "minimax_region", value });
                          }}
                        >
                          <option value="cn">国内（minimaxi.com）</option>
                          <option value="global">海外（minimax.io）</option>
                        </select>
                      </div>
                    )}

                    {v === "zai" && (
                      <div className="setting-row inline">
                        <label>区域</label>
                        <select
                          value={vc.zai_region ?? "global"}
                          onChange={(e) => {
                            const value = e.target.value as "cn" | "global";
                            setZaiRegion(value);
                            persistConfig({ type: "zai_region", value });
                          }}
                        >
                          <option value="cn">国内（open.bigmodel.cn）</option>
                          <option value="global">海外（api.z.ai）</option>
                        </select>
                      </div>
                    )}

                    {v === "deepseek" && (
                      <div className="usage-token-section">
                        <div className="ut-hint">
                          用量 Token（平台登录态）：用于获取当月消费、Token 用量等数据。
                          {hasUsageTok ? <span className="ut-ok"> 已配置</span> : <span className="ut-warn"> 未配置（仅显示余额）</span>}
                        </div>
                        <div className="ut-row">
                          <button
                            className="btn-mini"
                            onClick={handleStartUsageSync}
                            disabled={syncLoading}
                          >
                            {syncLoading ? "等待登录..." : "网页登录同步"}
                          </button>
                          <span className="ut-or">或</span>
                          <input
                            className="ut-input"
                            type="password"
                            placeholder="手动粘贴 usage_token"
                            value={usageTokenInput}
                            onChange={(e) => setUsageTokenInput(e.target.value)}
                            onKeyDown={(event) => {
                              if (event.key === "Enter") {
                                event.preventDefault();
                                void handleSaveUsageToken();
                              } else if (event.key === "Escape") {
                                setUsageTokenInput("");
                              }
                            }}
                          />
                          <button
                            className="btn-mini"
                            onClick={handleSaveUsageToken}
                            disabled={!usageTokenInput.trim() || tokenSaving}
                          >
                            {tokenSaving ? "验证中…" : "存入"}
                          </button>
                          {hasUsageTok && (
                            <button className="btn-mini danger" onClick={handleClearUsageToken}>清除</button>
                          )}
                          <span className="ut-info" tabIndex={0} aria-label="手动获取 usage_token 方法">
                            <Info size={13} />
                            <span className="ut-info-tip">
                              手动获取：打开{" "}
                              <a href="#" onClick={(e) => { e.preventDefault(); window.open("https://platform.deepseek.com", "_blank"); }}>
                                platform.deepseek.com
                              </a>
                              {" "}登录后，按 F12 控制台执行：
                              <code>copy(JSON.parse(sessionStorage.userToken).value)</code>
                              然后粘贴上方。
                            </span>
                          </span>
                        </div>
                        {syncStatus && (
                          <div className="ut-status" style={{ marginTop: 8, fontSize: 11, color: "#71717a" }}>
                            {syncStatus}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>

      {savedFlash && <div className="flash-toast">已保存</div>}
    </div>
  );
}
