import { useState, useEffect, useRef, type RefObject } from "react";
import { GripVertical, ArrowUpDown } from "lucide-react";
import { useStore } from "../store";
import { VENDOR_META, DEFAULT_VENDOR_ORDER } from "../types";
import type { Vendor } from "../types";
import { Logo } from "./Logo";
import { Dialog } from "./Dialog";
import { saveVendorOrder } from "../tauri-bridge";

/**
 * 主页厂商卡片自定义排序弹窗。
 * 仅展示当前已启用的厂商（与主页卡片一致），拖拽手柄重排，
 * “完成”时一次性写入 config.json（轻量命令，不触发调度器重启/刷新）。
 */
export function SortModal({
  open,
  onClose,
  triggerRef,
}: {
  open: boolean;
  onClose: () => void;
  triggerRef: RefObject<HTMLButtonElement | null>;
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
  const dragIndexRef = useRef<number | null>(null);
  const overIndexRef = useRef<number | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [announcement, setAnnouncement] = useState("");

  // 打开弹窗时同步初始顺序
  useEffect(() => {
    if (open) {
      setLocal(enabledOrdered);
      setError("");
      setAnnouncement("");
    } else {
      dragCleanupRef.current?.();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(
    () => () => {
      dragCleanupRef.current?.();
    },
    []
  );

  if (!open) return null;

  function moveItem(index: number, target: number) {
    if (target < 0 || target >= local.length || target === index) return;
    const moved = local[index];
    setLocal((items) => {
      const next = [...items];
      next.splice(index, 1);
      next.splice(target, 0, moved);
      return next;
    });
    setAnnouncement(
      `${VENDOR_META[moved].label} 已移动到第 ${target + 1} 位`
    );
  }

  // 用鼠标事件实现拖拽重排，避免 Tauri/WebView 层对原生 HTML5 DnD 的拦截。
  // onMouseDown 选中行 → 全局 mousemove 按指针位置确定目标行 → mouseup 落定。
  function handleMouseDown(e: React.MouseEvent, i: number) {
    // 忽略右键，避免与上下文菜单冲突
    if (e.button !== 0) return;
    e.preventDefault();
    dragIndexRef.current = i;
    overIndexRef.current = i;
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
        overIndexRef.current = n;
        setOverIndex((cur) => (cur === n ? cur : n));
      }
    };
    const onUp = () => {
      dragCleanupRef.current?.();
      const source = dragIndexRef.current;
      const target = overIndexRef.current;
      dragIndexRef.current = null;
      overIndexRef.current = null;
      setDragIndex(null);
      setOverIndex(null);
      if (source != null && target != null && source !== target) {
        moveItem(source, target);
      }
    };
    dragCleanupRef.current = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      dragCleanupRef.current = null;
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  async function handleDone() {
    setSaving(true);
    setError("");
    try {
      await saveVendorOrder(local);
      setVendorOrder(local);
      onClose();
    } catch (e) {
      console.error("saveVendorOrder failed:", e);
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  function handleReset() {
    setLocal(DEFAULT_VENDOR_ORDER.filter((v) => config.vendors[v]?.enabled));
  }

  const requestClose = () => {
    if (!saving) onClose();
  };

  return (
    <Dialog
      open={open}
      onClose={requestClose}
      triggerRef={triggerRef}
      titleId="sort-modal-title"
      className="sort-modal"
    >
        <div className="sort-head">
          <span className="sort-title" id="sort-modal-title">
            <ArrowUpDown size={13} style={{ verticalAlign: "middle", marginRight: 6 }} />
            自定义排序
          </span>
          <span className="sort-sub">拖动或使用上下方向键调整顺序</span>
        </div>

        <div className="sort-list">
          {local.map((v, i) => {
            const meta = VENDOR_META[v];
            return (
              <button
                type="button"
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
                onKeyDown={(event) => {
                  if (event.key === "ArrowUp") {
                    event.preventDefault();
                    moveItem(i, i - 1);
                  } else if (event.key === "ArrowDown") {
                    event.preventDefault();
                    moveItem(i, i + 1);
                  }
                }}
                aria-label={`${meta.label}，第 ${i + 1} 位。按上下方向键移动`}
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
              </button>
            );
          })}
          {local.length === 0 && (
            <div className="sort-empty">尚未启用任何厂商</div>
          )}
        </div>

        <div className="sr-only" aria-live="polite">
          {announcement}
        </div>
        {error && (
          <div className="sort-error" role="alert">
            保存失败：{error}
          </div>
        )}

        <div className="sort-footer">
          <button className="btn-mini" onClick={handleReset} disabled={local.length === 0}>
            重置默认
          </button>
          <div className="sort-footer-actions">
            <button className="btn-mini" onClick={requestClose} disabled={saving}>
              取消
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
    </Dialog>
  );
}
