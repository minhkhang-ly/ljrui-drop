import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Maximize, Scissors, X } from "lucide-react";
import type { PendingSnipImage } from "../types";

interface DragBox {
  startX: number;
  startY: number;
  curX: number;
  curY: number;
}

export function RegionSnipper() {
  const [snip, setSnip] = useState<PendingSnipImage | null>(null);
  const [drag, setDrag] = useState<DragBox | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    let active = true;
    const load = () => {
      void invoke<PendingSnipImage | null>("get_pending_snip").then((img) => {
        if (active && img) setSnip(img);
      });
    };
    load();

    let unsub: (() => void) | null = null;
    void listen("ljruidrop://snipper-ready", () => {
      setDrag(null);
      setSubmitting(false);
      load();
    }).then((fn) => {
      unsub = fn;
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void invoke("cancel_region_snip");
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      active = false;
      window.removeEventListener("keydown", onKeyDown);
      if (unsub) unsub();
    };
  }, []);

  if (!snip) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-[#060911] text-xs text-slate-400">
        Đang chuẩn bị ảnh chụp màn hình...
      </div>
    );
  }

  const rect = drag
    ? {
        left: Math.min(drag.startX, drag.curX),
        top: Math.min(drag.startY, drag.curY),
        width: Math.abs(drag.curX - drag.startX),
        height: Math.abs(drag.curY - drag.startY),
      }
    : null;

  const scaleX = containerRef.current
    ? snip.width / Math.max(1, containerRef.current.clientWidth)
    : 1;
  const scaleY = containerRef.current
    ? snip.height / Math.max(1, containerRef.current.clientHeight)
    : 1;

  const pixelW = rect ? Math.round(rect.width * scaleX) : 0;
  const pixelH = rect ? Math.round(rect.height * scaleY) : 0;

  async function handleFullScreen() {
    if (!snip || submitting) return;
    setSubmitting(true);
    await invoke("submit_region_snip", {
      x: 0,
      y: 0,
      width: snip.width,
      height: snip.height,
    });
  }

  async function handleMouseUp() {
    if (!drag || !rect || !snip || submitting) {
      setDrag(null);
      return;
    }
    if (rect.width < 8 || rect.height < 8) {
      setDrag(null);
      return;
    }
    setSubmitting(true);
    const x = Math.max(0, Math.round(rect.left * scaleX));
    const y = Math.max(0, Math.round(rect.top * scaleY));
    const width = Math.max(1, Math.round(rect.width * scaleX));
    const height = Math.max(1, Math.round(rect.height * scaleY));
    await invoke("submit_region_snip", { x, y, width, height });
  }

  return (
    <div
      ref={containerRef}
      onMouseDown={(e) => {
        if (e.button !== 0 || submitting) return;
        setDrag({
          startX: e.clientX,
          startY: e.clientY,
          curX: e.clientX,
          curY: e.clientY,
        });
      }}
      onMouseMove={(e) => {
        if (!drag || submitting) return;
        setDrag((prev) => (prev ? { ...prev, curX: e.clientX, curY: e.clientY } : null));
      }}
      onMouseUp={() => void handleMouseUp()}
      className="relative h-screen w-screen cursor-crosshair overflow-hidden bg-black select-none"
    >
      <img
        src={`data:image/png;base64,${snip.png_base64}`}
        alt="Frozen screen"
        draggable={false}
        className="pointer-events-none h-full w-full object-fill"
      />

      {!rect && <div className="pointer-events-none absolute inset-0 bg-black/45" />}

      {rect && (
        <div
          style={{
            left: rect.left,
            top: rect.top,
            width: rect.width,
            height: rect.height,
            boxShadow: "0 0 0 9999px rgba(0, 0, 0, 0.52)",
          }}
          className="pointer-events-none absolute border-2 border-[#00D4FF]"
        >
          <div className="absolute -top-7 left-0 rounded-md bg-[#060911]/95 px-2 py-0.5 font-mono text-[11px] font-semibold whitespace-nowrap text-[#00D4FF] ring-1 ring-[#00D4FF]/50">
            {pixelW} × {pixelH} px
          </div>
        </div>
      )}

      {/* Floating top toolbar */}
      <div
        onMouseDown={(e) => e.stopPropagation()}
        onMouseUp={(e) => e.stopPropagation()}
        className="fixed top-4 left-1/2 z-20 flex -translate-x-1/2 items-center gap-2 rounded-2xl border border-cyan-500/40 bg-[#060911]/92 px-3.5 py-2 text-xs text-slate-100 shadow-2xl backdrop-blur-md"
      >
        <Scissors className="h-4 w-4 text-[#00D4FF]" />
        <span className="hidden text-slate-300 sm:inline">
          Kéo chuột khoanh vùng để cắt &amp; gửi ngay
        </span>
        <button
          type="button"
          disabled={submitting}
          onClick={() => void handleFullScreen()}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-1 font-semibold text-slate-950 transition hover:brightness-110"
        >
          <Maximize className="h-3.5 w-3.5" />
          Chụp toàn màn hình
        </button>
        <button
          type="button"
          disabled={submitting}
          onClick={() => void invoke("cancel_region_snip")}
          className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800 px-2.5 py-1 text-slate-200 transition hover:bg-rose-500/30 hover:text-rose-200"
        >
          <X className="h-3.5 w-3.5" />
          Hủy (Esc)
        </button>
      </div>
    </div>
  );
}
