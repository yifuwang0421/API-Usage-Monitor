import { useEffect, useRef } from "react";
import * as echarts from "echarts";
import type { DailyUsage } from "../types";

// ─── Shared style constants ───
const FONT_MONO = "var(--mono)";

const fmtShort = (n: number) => {
  if (n >= 1e8) return (n / 1e6).toFixed(0) + "M";
  if (n >= 1e6) return (n / 1e6).toFixed(1) + "M";
  if (n >= 1e3) return (n / 1e3).toFixed(1) + "K";
  return String(Math.round(n));
};

const fmtAxis = (n: number) => {
  const value = Math.max(0, Math.round(n));
  if (value < 1e6) return "";
  if (value >= 1e9) return Math.round(value / 1e9) + "B";
  return Math.round(value / 1e6) + "M";
};

function buildYAxisScale(values: number[]) {
  const million = 1_000_000;
  const maxValue = Math.max(...values, 0);
  const maxMillions = Math.max(1, Math.ceil(maxValue / million));

  if (maxMillions <= 4) {
    return { max: maxMillions * million, interval: million };
  }

  const targetMillions = maxMillions / 4;
  const base = 10 ** Math.floor(Math.log10(targetMillions));
  const niceMultipliers = [1, 2, 5, 10];
  const multiplier = niceMultipliers.find((m) => m * base >= targetMillions) ?? 10;
  const intervalMillions = multiplier * base;
  const axisMaxMillions = Math.ceil(maxMillions / intervalMillions) * intervalMillions;

  return {
    max: axisMaxMillions * million,
    interval: Math.max(million, intervalMillions * million),
  };
}

const cssVar = (name: string, fallback: string) => {
  if (typeof window === "undefined") return fallback;
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback;
};

function buildMonthSeries(dailyUsage: DailyUsage[]) {
  const latest = dailyUsage.map((d) => d.date).sort().at(-1);
  const basis = latest ? new Date(`${latest}T00:00:00`) : new Date();
  const year = basis.getFullYear();
  const month = basis.getMonth();
  const daysInMonth = new Date(year, month + 1, 0).getDate();
  const byDate = new Map(dailyUsage.map((d) => [d.date, d]));

  const labels: string[] = [];
  const dates: string[] = [];
  const flashData: number[] = [];
  const proData: number[] = [];
  const tokenData: number[] = [];
  const costData: number[] = [];

  for (let day = 1; day <= daysInMonth; day += 1) {
    const mm = String(month + 1).padStart(2, "0");
    const dd = String(day).padStart(2, "0");
    const key = `${year}-${mm}-${dd}`;
    const entry = byDate.get(key);
    labels.push(`${dd}/${mm}`);
    dates.push(`${dd}/${mm}`);
    flashData.push(entry?.flashTokens ?? 0);
    proData.push(entry?.proTokens ?? 0);
    tokenData.push(entry?.totalTokens ?? 0);
    costData.push(entry?.totalCost ?? 0);
  }

  return { labels, dates, flashData, proData, tokenData, costData };
}

// ─── QuotaRing ───
export function QuotaRing({
  pct,
  color,
  size = 68,
  toneMode = "brand",
}: {
  pct: number;
  color: string;
  size?: number;
  toneMode?: "brand" | "remaining";
}) {
  const ref = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    if (!ref.current) return;
    if (!chartRef.current) {
      chartRef.current = echarts.init(ref.current, undefined, { renderer: "svg" });
    }
    const clamped = Math.max(0, Math.min(100, pct));
    const track = cssVar("--chart-track", "#E6EAF0");
    const ok = cssVar("--ok", "#059669");
    const err = cssVar("--err", "#DC2626");
    const tone = toneMode === "remaining" ? (clamped <= 20 ? err : ok) : color;

    chartRef.current.setOption({
      animation: false,
      series: [
        {
          type: "gauge",
          startAngle: 90,
          endAngle: -270,
          clockwise: true,
          min: 0,
          max: 100,
          radius: "86%",
          silent: true,
          pointer: { show: false },
          anchor: { show: false },
          progress: {
            show: true,
            overlap: false,
            roundCap: true,
            clip: true,
            itemStyle: { color: tone },
          },
          axisLine: {
            lineStyle: {
              width: 5.5,
              color: [[1, track]],
            },
          },
          splitLine: { show: false },
          axisTick: { show: false },
          axisLabel: { show: false },
          data: [{ value: clamped }],
          detail: { show: false },
        },
      ],
    }, true);

    const onResize = () => chartRef.current?.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chartRef.current?.dispose();
      chartRef.current = null;
    };
  }, [pct, color, size, toneMode]);

  return <div ref={ref} style={{ width: size, height: size }} />;
}

// ─── TrendChart ───
export function TrendChart({
  data,
  color,
  height = 36,
}: {
  data: number[];
  color: string;
  height?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    if (!ref.current) return;
    if (!chartRef.current) {
      chartRef.current = echarts.init(ref.current);
    }
    const xs = data.length > 1 ? data.map((_, i) => i) : [0, 1];
    const ys = data.length > 1 ? data : [data[0] ?? 0, data[0] ?? 0];

    chartRef.current.setOption({
      grid: { left: 0, right: 0, top: 2, bottom: 0 },
      xAxis: { type: "category", show: false, data: xs, boundaryGap: false },
      yAxis: { type: "value", show: false, scale: true },
      tooltip: { show: false },
      series: [
        {
          type: "line",
          data: ys,
          smooth: true,
          symbol: "none",
          lineStyle: { width: 1.5, color },
          areaStyle: {
            color: new echarts.graphic.LinearGradient(0, 0, 0, 1, [
              { offset: 0, color: color + "40" },
              { offset: 1, color: color + "00" },
            ]),
          },
        },
      ],
    });

    const onResize = () => chartRef.current?.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chartRef.current?.dispose();
      chartRef.current = null;
    };
  }, [data, color]);

  return <div ref={ref} style={{ width: "100%", height }} />;
}

// ─── DailyTokenChart (DeepSeek stacked bar, 30 days) ───
export function DailyTokenChart({
  dailyUsage,
  color,
  height = 180,
}: {
  dailyUsage: DailyUsage[];
  color: string;
  height?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    if (!ref.current || dailyUsage.length === 0) return;
    if (!chartRef.current) {
      chartRef.current = echarts.init(ref.current);
    }

    const { labels, dates, flashData, proData } = buildMonthSeries(dailyUsage);
    const totals = flashData.map((value, index) => value + proData[index]);
    const yAxisScale = buildYAxisScale(totals);
    const text = cssVar("--text", "#111827");
    const textDim = cssVar("--text-dim", "#6B7280");
    const textFaint = cssVar("--text-faint", "#9CA3AF");
    const border = cssVar("--border", "#E5E7EB");
    const gridLine = cssVar("--chart-grid", "#EEF2F7");

    const FLASH = "#94A3B8";
    const PRO = "#14B8A6";

    chartRef.current.setOption({
      animation: true,
      animationDuration: 260,
      animationEasing: "cubicOut",
      tooltip: {
        trigger: "axis",
        backgroundColor: cssVar("--tooltip-bg", "#FFFFFF"),
        borderColor: border,
        borderWidth: 1,
        padding: [6, 9, 6, 9],
        textStyle: { color: text, fontSize: 10, fontFamily: FONT_MONO },
        extraCssText: "border-radius: 8px;",
        axisPointer: { type: "shadow", shadowStyle: { color: "rgba(15,23,42,0.045)" } },
        formatter: (params: { seriesName: string; value: number; dataIndex: number }[]) => {
          const idx = params[0]?.dataIndex ?? 0;
          const day = dates[idx] ?? "";
          const flash = params.find((p) => p.seriesName === "Flash")?.value ?? 0;
          const pro = params.find((p) => p.seriesName === "Pro")?.value ?? 0;
          const total = flash + pro;
          return `<div style="font-size:10px;color:${textDim};margin-bottom:4px">${day}</div>
            <div style="display:flex;align-items:center;gap:6px;margin-bottom:2px">
              <span style="width:6px;height:6px;border-radius:2px;background:${FLASH};flex-shrink:0"></span>
              <span style="color:${textDim};font-size:10px">Flash</span>
              <span style="margin-left:auto;font-size:11px;font-weight:650;color:${text};font-family:${FONT_MONO}">${fmtShort(flash)}</span>
            </div>
            <div style="display:flex;align-items:center;gap:6px;margin-bottom:4px">
              <span style="width:6px;height:6px;border-radius:2px;background:${PRO};flex-shrink:0"></span>
              <span style="color:${textDim};font-size:10px">Pro</span>
              <span style="margin-left:auto;font-size:11px;font-weight:650;color:${text};font-family:${FONT_MONO}">${fmtShort(pro)}</span>
            </div>
            <div style="border-top:1px solid ${border};padding-top:4px;display:flex;justify-content:space-between">
              <span style="color:${textDim};font-size:10px">合计</span>
              <span style="font-size:11px;font-weight:700;color:${text};font-family:${FONT_MONO}">${fmtShort(total)}</span>
            </div>`;
        },
      },
      grid: { left: 30, right: 10, top: 8, bottom: 24, containLabel: false },
      xAxis: {
        type: "category",
        data: labels,
        splitLine: { show: false },
        axisLabel: {
          color: textFaint,
          fontSize: 9,
          fontFamily: FONT_MONO,
          margin: 6,
          hideOverlap: true,
          interval: (index: number) => index === 0 || (index + 1) % 5 === 0 || index === labels.length - 1,
        },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      yAxis: {
        type: "value",
        min: 0,
        max: yAxisScale.max,
        interval: yAxisScale.interval,
        axisLabel: {
          color: textFaint,
          fontSize: 9,
          fontFamily: FONT_MONO,
          align: "right",
          margin: 8,
          formatter: (v: number) => fmtAxis(v),
        },
        splitLine: { show: true, lineStyle: { color: gridLine, type: "solid", width: 1 } },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      series: [
        {
          name: "Flash",
          type: "bar",
          stack: "total",
          data: flashData.map((value, index) => ({
            value,
            itemStyle: { borderRadius: proData[index] > 0 ? [0, 0, 0, 0] : [2, 2, 0, 0] },
          })),
          barWidth: "36%",
          barMaxWidth: 6,
          itemStyle: { color: FLASH },
          emphasis: { disabled: true },
        },
        {
          name: "Pro",
          type: "bar",
          stack: "total",
          data: proData,
          barWidth: "36%",
          barMaxWidth: 6,
          itemStyle: {
            color: PRO,
            borderRadius: [2, 2, 0, 0],
          },
          emphasis: { disabled: true },
        },
      ],
    }, true);

    const onResize = () => chartRef.current?.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chartRef.current?.dispose();
      chartRef.current = null;
    };
  }, [dailyUsage, color]);

  if (dailyUsage.length === 0) {
    return (
      <div className="chart-placeholder" style={{ height }}>
        暂无每日数据
      </div>
    );
  }

  return <div ref={ref} style={{ width: "100%", height }} />;
}

// ─── DailyTokenChartSingle (OpenRouter single bar, 30 days) ───
export function DailyTokenChartSingle({
  dailyUsage,
  color,
  height = 180,
}: {
  dailyUsage: DailyUsage[];
  color: string;
  height?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  useEffect(() => {
    if (!ref.current || dailyUsage.length === 0) return;
    if (!chartRef.current) {
      chartRef.current = echarts.init(ref.current);
    }

    const { labels, dates, tokenData, costData } = buildMonthSeries(dailyUsage);
    const yAxisScale = buildYAxisScale(tokenData);
    const text = cssVar("--text", "#111827");
    const textDim = cssVar("--text-dim", "#6B7280");
    const textFaint = cssVar("--text-faint", "#9CA3AF");
    const border = cssVar("--border", "#E5E7EB");
    const gridLine = cssVar("--chart-grid", "#EEF2F7");

    chartRef.current.setOption({
      animation: true,
      animationDuration: 260,
      animationEasing: "cubicOut",
      tooltip: {
        trigger: "axis",
        backgroundColor: cssVar("--tooltip-bg", "#FFFFFF"),
        borderColor: border,
        borderWidth: 1,
        padding: [6, 9, 6, 9],
        textStyle: { color: text, fontSize: 10, fontFamily: FONT_MONO },
        extraCssText: "border-radius: 8px;",
        axisPointer: { type: "shadow", shadowStyle: { color: "rgba(15,23,42,0.045)" } },
        formatter: (params: { axisValue: string; dataIndex: number }[]) => {
          const idx = params[0]?.dataIndex ?? 0;
          const day = dates[idx] ?? "";
          const tokens = tokenData[idx] ?? 0;
          const cost = costData[idx] ?? 0;
          return `<div style="font-size:10px;color:${textDim};margin-bottom:4px">${day}</div>
            <div style="display:flex;align-items:center;gap:6px;margin-bottom:4px">
              <span style="width:6px;height:6px;border-radius:2px;background:${color};flex-shrink:0"></span>
              <span style="color:${textDim};font-size:10px">Tokens</span>
              <span style="margin-left:auto;font-size:11px;font-weight:650;color:${text};font-family:${FONT_MONO}">${fmtShort(tokens)}</span>
            </div>
            <div style="border-top:1px solid ${border};padding-top:4px;display:flex;justify-content:space-between">
              <span style="color:${textDim};font-size:10px">消耗</span>
              <span style="font-size:11px;font-weight:700;color:${text};font-family:${FONT_MONO}">$${cost.toFixed(4)}</span>
            </div>`;
        },
      },
      grid: { left: 30, right: 10, top: 8, bottom: 24, containLabel: false },
      xAxis: {
        type: "category",
        data: labels,
        splitLine: { show: false },
        axisLabel: {
          color: textFaint,
          fontSize: 9,
          fontFamily: FONT_MONO,
          margin: 6,
          hideOverlap: true,
          interval: (index: number) => index === 0 || (index + 1) % 5 === 0 || index === labels.length - 1,
        },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      yAxis: {
        type: "value",
        min: 0,
        max: yAxisScale.max,
        interval: yAxisScale.interval,
        axisLabel: {
          color: textFaint,
          fontSize: 9,
          fontFamily: FONT_MONO,
          align: "right",
          margin: 8,
          formatter: (v: number) => fmtAxis(v),
        },
        splitLine: { show: true, lineStyle: { color: gridLine, type: "solid", width: 1 } },
        axisLine: { show: false },
        axisTick: { show: false },
      },
      series: [
        {
          name: "Tokens",
          type: "bar",
          data: tokenData,
          barWidth: "36%",
          barMaxWidth: 6,
          itemStyle: {
            color: `${color}CC`,
            borderRadius: [2, 2, 0, 0],
          },
          emphasis: { disabled: true },
        },
      ],
    }, true);

    const onResize = () => chartRef.current?.resize();
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      chartRef.current?.dispose();
      chartRef.current = null;
    };
  }, [dailyUsage, color]);

  if (dailyUsage.length === 0) {
    return (
      <div className="chart-placeholder" style={{ height }}>
        暂无每日数据
      </div>
    );
  }

  return <div ref={ref} style={{ width: "100%", height }} />;
}
