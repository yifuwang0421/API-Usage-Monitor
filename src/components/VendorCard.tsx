import type { UsageSnapshot, Metric, MetricKind } from "../types";
import { VENDOR_META } from "../types";
import { useStore } from "../store";
import { Logo } from "./Logo";
import { QuotaRing, TrendChart, DailyTokenChart, DailyTokenChartSingle } from "./Charts";
import { CircleAlert } from "lucide-react";

function formatNumber(n: number): string {
  if (n >= 1_000_000) return (n / 1_000_000).toFixed(2) + "M";
  if (n >= 1_000) return (n / 1_000).toFixed(1) + "K";
  return n.toLocaleString();
}

function formatBalance(amount: number, currency: string): string {
  const symbol = currency === "CNY" ? "¥" : currency === "USD" ? "$" : "";
  return symbol + amount.toFixed(2);
}

function statusColor(status: UsageSnapshot["status"]): string {
  switch (status) {
    case "ok":
      return "var(--ok)";
    case "stale":
      return "var(--warn)";
    case "error":
      return "var(--err)";
    default:
      return "var(--text-faint)";
  }
}

function statusLabel(status: UsageSnapshot["status"]): string {
  switch (status) {
    case "ok":
      return "正常";
    case "stale":
      return "缓存";
    case "error":
      return "异常";
    default:
      return "未配置";
  }
}

function countdown(resetsAt: number | null): string | null {
  if (!resetsAt) return null;
  const diff = resetsAt - Date.now() / 1000;
  if (diff <= 0) return null;
  const h = Math.floor(diff / 3600);
  const m = Math.floor((diff % 3600) / 60);
  if (h > 0) return `${h}h${m}m 后重置`;
  return `${m}m 后重置`;
}

// 重置时间格式化：5h 窗口显示“HH:MM 重置”，周窗口显示“M月D日 重置”
function resetClock(resetsAt: number | null): string | null {
  if (!resetsAt) return null;
  if (resetsAt - Date.now() / 1000 <= 0) return null;
  const d = new Date(resetsAt * 1000);
  const hh = d.getHours().toString().padStart(2, "0");
  const mm = d.getMinutes().toString().padStart(2, "0");
  return `${hh}:${mm} 重置`;
}
function resetDate(resetsAt: number | null): string | null {
  if (!resetsAt) return null;
  if (resetsAt - Date.now() / 1000 <= 0) return null;
  const d = new Date(resetsAt * 1000);
  return `${d.getMonth() + 1}月${d.getDate()}日 重置`;
}

function cacheAge(lastUpdated: number): string {
  const seconds = Math.max(0, Math.floor(Date.now() / 1000 - lastUpdated));
  if (seconds < 60) return "不到 1 分钟前";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} 分钟前`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} 小时前`;
  return `${Math.floor(hours / 24)} 天前`;
}

// 渲染单个指标的主数值
function metricPrimary(kind: MetricKind): string {
  if (kind.type === "percentage") return `${Math.round(kind.used_pct)}%`;
  if (kind.type === "amount") {
    const { used, limit, unit } = kind as Extract<MetricKind, { type: "amount" }>;
    if (limit > 0) return `${formatNumber(used)} / ${formatNumber(limit)} ${unit}`;
    return `${formatNumber(used)} ${unit}`;
  }
  return formatBalance(kind.amount, kind.currency);
}

function MetricRow({ metric, color }: { metric: Metric; color: string }) {
  const cd = countdown(metric.resets_at);
  const isPct = metric.kind.type === "percentage";

  return (
    <div className="metric-row">
      <div className="metric-left">
        {isPct && (
          <QuotaRing
            pct={(metric.kind as Extract<MetricKind, { type: "percentage" }>).used_pct}
            color={color}
            size={64}
          />
        )}
        <div className="metric-info">
          <div className="metric-name">{metric.display_name}</div>
          <div className="metric-value mono">{metricPrimary(metric.kind)}</div>
          {cd && <div className="metric-cd">{cd}</div>}
        </div>
      </div>
      {!isPct && metric.trend.length > 1 && (
        <div className="metric-trend">
          <TrendChart data={metric.trend} color={color} />
        </div>
      )}
    </div>
  );
}

// 配额卡片：两个并排的圆环（剩余百分比 + 重置时间）
// 圆环与百分比均表示“剩余”额度（100 - 已用），而非已用。
// OpenAI / MiniMax / Kimi / 智谱共用此布局。
function QuotaMetrics({ snapshot, color }: { snapshot: UsageSnapshot; color: string }) {
  const session = snapshot.metrics.find((m) => m.key === "session");
  const weekly = snapshot.metrics.find((m) => m.key === "weekly");

  // 显示剩余额度：1 - 已用百分比
  const sessionRemain = session?.kind.type === "percentage"
    ? Math.max(0, Math.min(100, 100 - session.kind.used_pct))
    : null;
  const weeklyRemain = weekly?.kind.type === "percentage"
    ? Math.max(0, Math.min(100, 100 - weekly.kind.used_pct))
    : null;

  return (
    <div className="openai-metrics">
      {sessionRemain !== null && (
        <div className="quota-card">
          <QuotaRing pct={sessionRemain} color={color} size={46} toneMode="remaining" />
          <div className="quota-card-info">
            <div className="quota-card-label">5h 剩余限额</div>
            <div className="quota-card-pct mono">{Math.round(sessionRemain)}%</div>
            {resetClock(session!.resets_at) && (
              <div className="quota-card-reset">{resetClock(session!.resets_at)}</div>
            )}
          </div>
        </div>
      )}
      {weeklyRemain !== null && (
        <div className="quota-card">
          <QuotaRing pct={weeklyRemain} color={color} size={46} toneMode="remaining" />
          <div className="quota-card-info">
            <div className="quota-card-label">周剩余限额</div>
            <div className="quota-card-pct mono">{Math.round(weeklyRemain)}%</div>
            {resetDate(weekly!.resets_at) && (
              <div className="quota-card-reset">{resetDate(weekly!.resets_at)}</div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

// 余额 + 本月消耗 双卡片布局，DeepSeek（¥）与 OpenRouter（$）共用。
// 余额来自 balance 指标，货币符号按 currency 字段（CNY→¥、USD→$）。
// 本月消耗来自 amount 指标，符号取 unit 字段（DeepSeek "¥"、OpenRouter "$"）。
// 每日柱状图：DeepSeek 用 Flash/Pro 双柱，OpenRouter 用单柱（模型不固定）。
function BalanceCostMetrics({
  balanceMetric,
  costMetric,
  dailyUsage,
  color,
  vendor,
  stale,
}: {
  balanceMetric: UsageSnapshot["metrics"][number] | null;
  costMetric: UsageSnapshot["metrics"][number] | null;
  dailyUsage?: UsageSnapshot["dailyUsage"];
  color: string;
  vendor: UsageSnapshot["vendor"];
  stale: boolean;
}) {
  const hasDailyChart = dailyUsage && dailyUsage.length > 0;
  const keepOpenRouterSlots = vendor === "openrouter";
  return (
    <div className="deepseek-summary">
      <div className="ds-metric-cards">
        {(keepOpenRouterSlots || (balanceMetric && balanceMetric.kind.type === "balance")) && (
          <div className="ds-metric-card">
            <div className="ds-metric-label">账户余额</div>
            <div className={`ds-metric-value mono${balanceMetric ? "" : " is-empty"}`}>
              {balanceMetric?.kind.type === "balance"
                ? formatBalance(balanceMetric.kind.amount, balanceMetric.kind.currency)
                : "--"}
            </div>
          </div>
        )}
        {(keepOpenRouterSlots || (costMetric && costMetric.kind.type === "amount")) && (
          <div className="ds-metric-card">
            <div className="ds-metric-label">本月消耗</div>
            <div className={`ds-metric-value mono${costMetric ? "" : " is-empty"}`}>
              {costMetric?.kind.type === "amount"
                ? `${costMetric.kind.unit}${costMetric.kind.used.toFixed(2)}`
                : "--"}
            </div>
          </div>
        )}
      </div>
      {(hasDailyChart || keepOpenRouterSlots) && (
        <div className="ds-daily-chart">
          <div className="ds-chart-title">
            当月每日 Token 消耗
          </div>
          {hasDailyChart && vendor === "openrouter" ? (
            <DailyTokenChartSingle dailyUsage={dailyUsage!} color={color} height={164} />
          ) : hasDailyChart ? (
            <DailyTokenChart dailyUsage={dailyUsage!} color={color} height={164} />
          ) : (
            <div className="ds-chart-empty">
              {stale ? "每日明细更新失败" : "近 30 天暂无每日用量"}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

export function VendorCard({ snapshot }: { snapshot: UsageSnapshot }) {
  const meta = VENDOR_META[snapshot.vendor];
  const setView = useStore((s) => s.setView);
  const isDeepSeek = snapshot.vendor === "deepseek";
  // 走双圆环配额布局的厂商：OpenAI / MiniMax / Kimi / 智谱
  const isQuotaVendor =
    snapshot.vendor === "openai" ||
    snapshot.vendor === "minimax" ||
    snapshot.vendor === "kimi" ||
    snapshot.vendor === "zai";
  // 走“账户余额 + 本月消耗”双卡片布局的厂商：DeepSeek（¥）/ OpenRouter（$）
  const isBalanceCostVendor = snapshot.vendor === "deepseek" || snapshot.vendor === "openrouter";

  // 提取余额和本月消耗两个核心指标（DeepSeek / OpenRouter 共用 key）
  const balanceMetric = isBalanceCostVendor
    ? snapshot.metrics.find((m) => m.key === "total" && m.kind.type === "balance")
    : null;
  const costMetric = isBalanceCostVendor
    ? snapshot.metrics.find((m) => m.key === "total_cost" && m.kind.type === "amount")
    : null;

  // 其他厂商：最多显示 3 个指标
  const dots = isBalanceCostVendor || isQuotaVendor ? [] : snapshot.metrics.slice(0, 3);

  // 每日柱状图：DeepSeek 和 OpenRouter（/activity）都有 dailyUsage 数据
  const hasDailyChart =
    (isDeepSeek || snapshot.vendor === "openrouter") &&
    snapshot.dailyUsage &&
    snapshot.dailyUsage.length > 0;
  const hasBalanceCostData = balanceMetric || costMetric || hasDailyChart;
  const hasQuotaData = isQuotaVendor && snapshot.metrics.length > 0;
  // 非余额消耗类 / 配额类厂商时的空判断
  const hasOtherData = !isBalanceCostVendor && !isQuotaVendor && dots.length > 0;

  return (
    <div className="vendor-card" style={{ ["--logo-color" as string]: meta.brand_color }}>
      <div className="card-head">
        <div className="card-brand">
          <Logo vendor={snapshot.vendor} size={26} />
          <div className="card-titles">
            <div className="card-label">
              {meta.label}
              {meta.experimental && <span className="badge-exp">实验</span>}
            </div>
            <div className="card-sub">
              <span className="status-dot" style={{ background: statusColor(snapshot.status) }} />
              {statusLabel(snapshot.status)}
              {snapshot.status === "stale" && snapshot.error && (
                <span
                  className="status-info"
                  tabIndex={0}
                  aria-label={`实时更新失败，正在显示 ${cacheAge(snapshot.last_updated)}的缓存：${snapshot.error}`}
                >
                  <CircleAlert size={11} aria-hidden="true" />
                  <span className="status-info-tip" role="tooltip">
                    <span className="status-info-title">
                      实时更新失败，正在显示 {cacheAge(snapshot.last_updated)}的缓存
                    </span>
                    <span className="status-info-error">{snapshot.error}</span>
                  </span>
                </span>
              )}
            </div>
          </div>
        </div>
        <div className="card-time mono">
          {snapshot.last_updated
            ? new Date(snapshot.last_updated * 1000).toLocaleTimeString("zh-CN", {
                hour: "2-digit",
                minute: "2-digit",
              })
            : "--:--"}
        </div>
      </div>

      {snapshot.status === "not_configured" ? (
        <div className="card-empty">
          <div>未配置</div>
          <button className="btn-mini" onClick={() => setView("settings")}>
            去启用
          </button>
        </div>
      ) : snapshot.status === "error" && snapshot.error ? (
        <div className="card-error">{snapshot.error}</div>
      ) : snapshot.last_updated === 0 ? (
        <div className="skeleton-card" style={{ border: "none", padding: "4px 0" }}>
          <div className="skeleton-line med" />
          <div className="skeleton-line short" style={{ marginTop: 10 }} />
        </div>
      ) : !hasBalanceCostData && !hasQuotaData && !hasOtherData ? (
        <div className="card-empty">暂无数据</div>
      ) : (
        <>
          {/* ── 余额消耗类厂商（DeepSeek / OpenRouter）：账户余额 + 本月消耗 ── */}
          {isBalanceCostVendor && (
            <BalanceCostMetrics
              balanceMetric={balanceMetric ?? null}
              costMetric={costMetric ?? null}
              dailyUsage={snapshot.dailyUsage}
              color={meta.brand_color}
              vendor={snapshot.vendor}
              stale={snapshot.status === "stale"}
            />
          )}

          {/* ── 配额类厂商（OpenAI / MiniMax / Kimi / 智谱）：双圆环配额卡片 ── */}
          {isQuotaVendor && <QuotaMetrics snapshot={snapshot} color={meta.brand_color} />}

          {/* ── 其他厂商：常规指标列表 ── */}
          {!isBalanceCostVendor && !isQuotaVendor && hasOtherData && (
            <div className="card-metrics">
              {dots.map((m) => (
                <MetricRow key={m.key} metric={m} color={meta.brand_color} />
              ))}
            </div>
          )}
        </>
      )}
    </div>
  );
}
