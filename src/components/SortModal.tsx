import { useState, useEffect } from "react";
import { GripVertical, ArrowUpDown } from "lucide-react";
import { useStore } from "../store";
import { VENDOR_META, DEFAULT_VENDOR_ORDER } from "../types";
import type { Vendor } from "../types";
import { Logo } from "./Logo";
import { saveVendorOrder } from "../tauri-bridge";

/**
 * 主页厂商卡片自定义排序弹窗。
 * 仅展示当前已启用的厂商（与主页卡片一致），拖拽手柄重排，
 * “完成”时一次性写入 config.json（轻量命令，不触发调度器重启/刷新）。
 */
export function SortModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const vendorOrder = useStore((s) => s.vendorOrder);
  const config = useStore((s) => s.config);
  const setVendorOrder = useStore((s) => s.setVendorOrder);

  // 当前已启用的厂商（按 vendorOrder 排序，未覆盖者由 store 兜底追加）
  const enabledOrdered: Vendor[] = vendorOrder.filter(
    (v) => config.vendors[v]?.enabled
  );

  const [local, setLocal] = useState<Vendor[]>(enabledOrdered);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [overIndex, setOverIndex] = useState<number | null>(null);
  const [saving, setSaving] = useState(false);

  // 打开弹窗时同步初始顺序
  useEffect(() => {
    if (open) setLocal(enabledOrdered);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Esc 关闭
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  // 用鼠标事件实现拖拽重排，避免 Tauri/WebView 层对原生 HTML5 DnD 的拦截。
  // onMouseDown 选中行 → 全局 mousemove 按指针位置确定目标行 → mouseup 落定。
  function handleMouseDown(e: React.MouseEvent, i: number) {
    // 忽略右键，避免与上下文菜单冲突
    if (e.button !== 0) return;
    e.preventDefault();
    setDragIndex(i);

    const onMove = (ev: MouseEvent) => {
      const target = document
        .elementsFromPoint(ev.clientX, ev.clientY)
        .find((el) => el instanceof HTMLElement && el.dataset.sortIdx != null) as
        | HTMLElement
        | undefined;
      const idx = target?.dataset.sortIdx;
      if (idx != null) {
        const n = Number(idx);
        setOverIndex((cur) => (cur === n ? cur : n));
      }
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      setDragIndex((src) => {
        setOverIndex((over) => {
          if (src != null && over != null && src !== over) {
            setLocal((arr) => {
              const next = [...arr];
              const [moved] = next.splice(src, 1);
              next.splice(over, 0, moved);
              return next;
            });
          }
          return null;
        });
        return null;
      });
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  async function handleDone() {
    setSaving(true);
    // 先同步 store，主页立即按新顺序重排；再异步落盘。
    setVendorOrder(local);
    try {
      await saveVendorOrder(local);
    } catch (e) {
      console.error("saveVendorOrder failed:", e);
    } finally {
      setSaving(false);
      onClose();
    }
  }

  function handleReset() {
    setLocal(DEFAULT_VENDOR_ORDER.filter((v) => config.vendors[v]?.enabled));
  }

  return (
    <div className="sort-overlay" onMouseDown={onClose}>
      <div
        className="sort-modal"
        onMouseDown={(e) => e.stopPropagation()}
        role="dialog"
        aria-label="自定义排序"
      >
        <div className="sort-head">
          <span className="sort-title">
            <ArrowUpDown size={13} style={{ verticalAlign: "middle", marginRight: 6 }} />
            自定义排序
          </span>
          <span className="sort-sub">拖动调整厂商卡片顺序</span>
        </div>

        <div className="sort-list">
          {local.map((v, i) => {
            const meta = VENDOR_META[v];
            return (
              <div
                key={v}
                data-sort-idx={i}
                className={
                  "sort-row" +
                  (dragIndex === i ? " dragging" : "") +
                  (overIndex === i && dragIndex !== null && dragIndex !== i
                    ? " drop-target"
                    : "")
                }
                onMouseDown={(e) => handleMouseDown(e, i)}
              >
                <span className="sort-handle" aria-hidden>
                  <GripVertical size={14} />
                </span>
                <span
                  className="sort-logo"
                  style={{ ["--logo-color" as string]: meta.brand_color }}
                >
                  <Logo vendor={v} size={22} />
                </span>
                <span className="sort-name">{meta.label}</span>
              </div>
            );
          })}
          {local.length === 0 && (
            <div className="sort-empty">尚未启用任何厂商</div>
          )}
        </div>

        <div className="sort-footer">
          <button className="btn-mini" onClick={handleReset} disabled={local.length === 0}>
            重置默认
          </button>
          <button
            className="btn-primary sort-done"
            onClick={handleDone}
            disabled={saving || local.length === 0}
          >
            {saving ? "保存中…" : "完成"}
          </button>
        </div>
      </div>
    </div>
  );
}
