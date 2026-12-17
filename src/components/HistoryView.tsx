import { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { startDrag } from "@crabnebula/tauri-plugin-drag";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  CheckCircle2,
  Clipboard,
  Copy,
  ExternalLink,
  FolderOpen,
  GripVertical,
  HardDriveDownload,
  MessageSquareText,
  Repeat,
  Search,
  Trash2,
} from "lucide-react";
import {
  extractFirstHttpUrl,
  formatBytes,
  formatTimestamp,
  type IncompleteTransferInfo,
  type PeerInfo,
  type TransferHistoryItem,
} from "../types";

interface Props {
  items: TransferHistoryItem[];
  incompleteTransfers: IncompleteTransferInfo[];
  selectedOnlinePeers: PeerInfo[];
  onOpenFolder: (path?: string) => void;
  onOpenFile: (path: string) => void;
  onOpenUrl: (url: string) => void;
  onResendItem: (item: TransferHistoryItem) => Promise<void>;
  onClearHistory: () => Promise<void>;
  onDiscardIncomplete: (checkpointPath: string) => Promise<void>;
}

const IMAGE_EXT_RE = /\.(png|jpe?g|webp|gif)$/i;
const FALLBACK_DRAG_ICON =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

function ImageThumbnail({ path }: { path: string }) {
  const [src, setSrc] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    invoke<string | null>("get_image_thumbnail", { path })
      .then((res) => {
        if (!cancelled && res) setSrc(res);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [path]);

  if (!src) return null;
  return (
    <img
      src={src}
      alt="preview"
      className="h-11 w-11 shrink-0 rounded-lg border border-slate-700/80 object-cover shadow-sm"
    />
  );
}

export function HistoryView({
  items,
  incompleteTransfers,
  selectedOnlinePeers,
  onOpenFolder,
  onOpenFile,
  onOpenUrl,
  onResendItem,
  onClearHistory,
  onDiscardIncomplete,
}: Props) {
  const [query, setQuery] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [copiedPathId, setCopiedPathId] = useState<string | null>(null);
  const [resendingId, setResendingId] = useState<string | null>(null);
  const [clearing, setClearing] = useState(false);
  const [discardingPath, setDiscardingPath] = useState<string | null>(null);

  function handleDragMouseDown(e: React.MouseEvent, paths: string[]) {
    if (e.button !== 0 || paths.length === 0) return;
    const startX = e.clientX;
    const startY = e.clientY;
    let triggered = false;

    const onMove = (ev: MouseEvent) => {
      if (triggered) return;
      const dx = ev.clientX - startX;
      const dy = ev.clientY - startY;
      if (Math.hypot(dx, dy) >= 5) {
        triggered = true;
        cleanup();
        const iconPath = paths.find((p) => IMAGE_EXT_RE.test(p)) ?? FALLBACK_DRAG_ICON;
        void startDrag({ item: paths, icon: iconPath, mode: "copy" }).catch(() => {});
      }
    };

    const onUp = () => {
      cleanup();
    };

    const cleanup = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (item) =>
        item.file_name.toLowerCase().includes(q) ||
        item.peer_name.toLowerCase().includes(q) ||
        (item.quick_text && item.quick_text.toLowerCase().includes(q)),
    );
  }, [items, query]);

  async function copyQuickText(id: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1500);
    } catch {
      // ignore
    }
  }

  async function copySavedPath(id: string, path: string) {
    try {
      await navigator.clipboard.writeText(path);
      setCopiedPathId(id);
      setTimeout(() => setCopiedPathId((prev) => (prev === id ? null : prev)), 1500);
    } catch {
      // ignore
    }
  }

  async function handleResend(item: TransferHistoryItem) {
    if (resendingId) return;
    setResendingId(item.id);
    try {
      await onResendItem(item);
    } finally {
      setResendingId(null);
    }
  }

  async function handleClear() {
    if (clearing || items.length === 0) return;
    setClearing(true);
    try {
      await onClearHistory();
    } finally {
      setClearing(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {/* Persistent Resume Checkpoints (.ljruipart) */}
      {incompleteTransfers.length > 0 && (
        <div className="rounded-2xl border border-amber-500/35 bg-amber-500/8 p-3.5">
          <div className="mb-2 flex items-center gap-2 text-xs font-semibold text-amber-200">
            <HardDriveDownload className="h-4 w-4 text-amber-400" />
            Tệp tải dở có thể tiếp tục (Resume Checkpoints — {incompleteTransfers.length})
          </div>
          <div className="max-h-36 space-y-2 overflow-y-auto pr-1">
            {incompleteTransfers.map((cp) => (
              <div
                key={cp.checkpoint_path}
                className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/20 bg-[#060911]/85 px-3 py-2 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-2">
                    <span className="truncate font-medium text-white">{cp.file_name}</span>
                    <span className="shrink-0 font-mono text-[11px] text-amber-300 tabular-nums">
                      {formatBytes(cp.downloaded_bytes)} / {formatBytes(cp.total_bytes)} (
                      {cp.percent.toFixed(1)}%)
                    </span>
                  </div>
                  <div className="mt-1.5 h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
                    <div
                      className="h-full rounded-full bg-gradient-to-r from-amber-400 to-[#00D4FF]"
                      style={{ width: `${Math.min(100, Math.max(0, cp.percent))}%` }}
                    />
                  </div>
                </div>
                <button
                  type="button"
                  disabled={discardingPath === cp.checkpoint_path}
                  onClick={async () => {
                    setDiscardingPath(cp.checkpoint_path);
                    try {
                      await onDiscardIncomplete(cp.checkpoint_path);
                    } finally {
                      setDiscardingPath(null);
                    }
                  }}
                  className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-rose-500/15 px-2.5 py-1.5 text-[11px] font-medium text-rose-300 transition hover:bg-rose-500/25 disabled:opacity-40"
                >
                  <Trash2 className="h-3 w-3" />
                  Xóa tệp tạm
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Search + Clear Toolbar */}
      <div className="flex items-center gap-2">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-slate-500" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Tìm theo tên tệp, thiết bị hoặc nội dung ghi chú..."
            className="w-full rounded-xl border border-slate-800 bg-[#111827]/80 py-2 pr-3 pl-9 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
          />
        </div>
        {items.length > 0 && (
          <button
            type="button"
            disabled={clearing}
            onClick={handleClear}
            className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs font-medium text-rose-300 transition hover:bg-rose-500/20 disabled:opacity-50"
          >
            <Trash2 className="h-3.5 w-3.5" />
            Xóa lịch sử
          </button>
        )}
      </div>

      {filtered.length === 0 ? (
        <div className="glass-panel flex flex-1 flex-col items-center justify-center rounded-2xl p-10 text-center">
          <p className="text-sm font-medium text-slate-300">
            {items.length === 0
              ? "Chưa có lịch sử truyền dữ liệu"
              : "Không tìm thấy mục nào khớp từ khóa"}
          </p>
          <p className="mt-1 text-xs text-slate-500">
            Mọi phiên truyền tệp, ghi chú, Web Drop và clipboard sẽ xuất hiện tại đây.
          </p>
        </div>
      ) : (
        <div className="flex-1 space-y-2.5 overflow-y-auto pr-1">
          {filtered.map((item) => {
            const isSend = item.direction === "send";
            const openPath = item.saved_paths[0];
            const canDragOut = item.saved_paths.length > 0 && !item.is_clipboard;
            const hasImageThumb = Boolean(openPath && IMAGE_EXT_RE.test(openPath));
            const quickUrl = item.quick_text ? extractFirstHttpUrl(item.quick_text) : null;

            return (
              <div
                key={item.id}
                className="glass-panel flex items-center justify-between gap-3 rounded-xl px-4 py-3 transition hover:border-cyan-500/30"
              >
                <div className="flex min-w-0 items-center gap-3">
                  {canDragOut && (
                    <button
                      type="button"
                      onMouseDown={(e) => handleDragMouseDown(e, item.saved_paths)}
                      title="Kéo thả tệp này sang Zalo, Discord, Photoshop hoặc Explorer"
                      className="flex h-8 w-6 shrink-0 cursor-grab items-center justify-center rounded-md text-slate-500 transition hover:bg-slate-800 hover:text-cyan-300 active:cursor-grabbing"
                    >
                      <GripVertical className="h-4 w-4" />
                    </button>
                  )}
                  {hasImageThumb && openPath ? (
                    <ImageThumbnail path={openPath} />
                  ) : (
                    <div
                      className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${
                        item.quick_text
                          ? "bg-violet-500/15 text-violet-300"
                          : item.is_clipboard
                            ? "bg-indigo-500/15 text-indigo-300"
                            : isSend
                              ? "bg-blue-500/15 text-blue-300"
                              : "bg-cyan-500/15 text-[#00D4FF]"
                      }`}
                    >
                      {item.quick_text ? (
                        <MessageSquareText className="h-4 w-4" />
                      ) : item.is_clipboard ? (
                        <Clipboard className="h-4 w-4" />
                      ) : isSend ? (
                        <ArrowUpRight className="h-4 w-4" />
                      ) : (
                        <ArrowDownLeft className="h-4 w-4" />
                      )}
                    </div>
                  )}

                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      {openPath && !item.is_clipboard ? (
                        <button
                          type="button"
                          onClick={() => onOpenFile(openPath)}
                          title="Nhấp để mở tệp trực tiếp"
                          className="cursor-pointer truncate text-left text-sm font-medium text-white underline-offset-2 transition hover:text-[#00D4FF] hover:underline"
                        >
                          {item.file_name}
                        </button>
                      ) : (
                        <p className="truncate text-sm font-medium text-white">{item.file_name}</p>
                      )}
                      {item.verified_blake3 && (
                        <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300">
                          <CheckCircle2 className="h-3 w-3" />
                          BLAKE3
                        </span>
                      )}
                    </div>
                    <p className="mt-0.5 text-xs text-slate-400">
                      {isSend ? "Gửi tới" : "Nhận từ"}{" "}
                      <span className="text-slate-200">{item.peer_name}</span> •{" "}
                      {formatBytes(item.total_bytes)}
                      {item.avg_speed_mbps > 0 && ` • ${item.avg_speed_mbps.toFixed(1)} MB/s`} •{" "}
                      {formatTimestamp(item.timestamp)}
                    </p>
                    {item.quick_text && (
                      <p className="mt-1 line-clamp-2 rounded-lg border border-slate-800/80 bg-[#060911]/80 px-2.5 py-1 font-mono text-[11px] break-all text-slate-300">
                        {item.quick_text}
                      </p>
                    )}
                    {!item.quick_text && openPath && (
                      <p className="mt-0.5 truncate font-mono text-[10px] text-slate-500">
                        {openPath}
                      </p>
                    )}
                  </div>
                </div>

                <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                  {item.quick_text && (
                    <>
                      <button
                        type="button"
                        onClick={() => copyQuickText(item.id, item.quick_text!)}
                        className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800/80 px-2.5 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-cyan-500/20 hover:text-cyan-200"
                      >
                        {copiedId === item.id ? (
                          <Check className="h-3.5 w-3.5 text-emerald-400" />
                        ) : (
                          <Copy className="h-3.5 w-3.5" />
                        )}
                        {copiedId === item.id ? "Đã copy" : "Copy"}
                      </button>
                      {quickUrl && (
                        <button
                          type="button"
                          onClick={() => onOpenUrl(quickUrl)}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-2.5 py-1.5 text-xs font-medium text-cyan-200 transition hover:bg-cyan-500/25"
                        >
                          <ExternalLink className="h-3.5 w-3.5" />
                          Mở Link
                        </button>
                      )}
                    </>
                  )}
                  {(openPath || item.quick_text) && (
                    <button
                      type="button"
                      disabled={selectedOnlinePeers.length === 0 || resendingId === item.id}
                      onClick={() => void handleResend(item)}
                      title={
                        selectedOnlinePeers.length > 0
                          ? `Gửi lại sang ${selectedOnlinePeers.map((p) => p.alias || p.device_name).join(", ")}`
                          : "Chọn thiết bị trực tuyến ở cột trái để gửi lại"
                      }
                      className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-2.5 py-1.5 text-xs font-medium text-cyan-200 transition hover:bg-cyan-500/25 disabled:cursor-not-allowed disabled:opacity-40"
                    >
                      <Repeat className="h-3.5 w-3.5" />
                      {resendingId === item.id ? "Đang gửi..." : "Gửi lại"}
                    </button>
                  )}
                  {openPath && !item.is_clipboard && (
                    <button
                      type="button"
                      onClick={() => void copySavedPath(item.id, openPath)}
                      title="Copy đường dẫn tệp"
                      className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-slate-800/80 px-2.5 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-cyan-500/20 hover:text-cyan-200"
                    >
                      {copiedPathId === item.id ? (
                        <Check className="h-3.5 w-3.5 text-emerald-400" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" />
                      )}
                      {copiedPathId === item.id ? "Đã copy" : "Copy đường dẫn"}
                    </button>
                  )}
                  {!item.is_clipboard && (
                    <button
                      type="button"
                      onClick={() => onOpenFolder(openPath)}
                      title="Mở thư mục chứa tệp"
                      className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg bg-slate-800/80 px-3 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-cyan-500/20 hover:text-cyan-200"
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      Mở thư mục
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
