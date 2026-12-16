import { useState } from "react";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  Clipboard,
  Copy,
  Cpu,
  Image as ImageIcon,
  Send,
  Trash2,
} from "lucide-react";
import {
  formatBytes,
  formatTimestamp,
  type ClipboardHistoryItem,
  type PeerInfo,
} from "../types";

interface Props {
  items: ClipboardHistoryItem[];
  selectedPeers: PeerInfo[];
  onRestore: (id: string) => Promise<void>;
  onResend: (id: string) => Promise<void>;
  onClear: () => Promise<void>;
}

export function ClipboardView({ items, selectedPeers, onRestore, onResend, onClear }: Props) {
  const onlinePeers = selectedPeers.filter((p) => p.online);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [sendingId, setSendingId] = useState<string | null>(null);
  const [clearing, setClearing] = useState(false);

  async function handleRestore(id: string) {
    await onRestore(id);
    setCopiedId(id);
    setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1500);
  }

  async function handleResend(id: string) {
    setSendingId(id);
    try {
      await onResend(id);
    } finally {
      setSendingId(null);
    }
  }

  async function handleClear() {
    if (clearing || items.length === 0) return;
    setClearing(true);
    try {
      await onClear();
    } finally {
      setClearing(false);
    }
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {/* RAM-Only Privacy Banner */}
      <div className="glass-panel flex flex-wrap items-center justify-between gap-2 rounded-xl px-4 py-3">
        <div className="flex items-center gap-2.5 text-xs">
          <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-cyan-500/12 text-[#00D4FF]">
            <Cpu className="h-4 w-4" />
          </div>
          <div>
            <p className="font-semibold text-white">
              Bộ đệm Clipboard trên RAM ({items.length}/20 mục)
            </p>
            <p className="text-[11px] text-slate-400">
              Tuyệt đối không ghi ra ổ đĩa — tự động xóa sạch hoàn toàn khi thoát LjruiDrop.
            </p>
          </div>
        </div>

        {items.length > 0 && (
          <button
            type="button"
            disabled={clearing}
            onClick={handleClear}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-1.5 text-xs font-medium text-rose-300 transition hover:bg-rose-500/20 disabled:opacity-50"
          >
            <Trash2 className="h-3.5 w-3.5" />
            Xóa RAM
          </button>
        )}
      </div>

      {items.length === 0 ? (
        <div className="glass-panel flex flex-1 flex-col items-center justify-center rounded-2xl p-10 text-center">
          <Clipboard className="mb-3 h-8 w-8 text-slate-600" />
          <p className="text-sm font-medium text-slate-300">Chưa có mục Clipboard nào trong RAM</p>
          <p className="mt-1 max-w-sm text-xs text-slate-500">
            Mọi văn bản hoặc ảnh chụp màn hình bạn copy, gửi (Ctrl+Shift+D) hoặc nhận qua LAN sẽ
            xuất hiện ở đây tối đa 20 mục gần nhất.
          </p>
        </div>
      ) : (
        <div className="flex-1 space-y-2 overflow-y-auto pr-1">
          {items.map((item) => {
            const isImage = item.mime.startsWith("image/");
            const dirLabel =
              item.direction === "sent"
                ? `Đã gửi${item.peer_name ? ` tới ${item.peer_name}` : ""}`
                : item.direction === "received"
                  ? `Nhận từ ${item.peer_name ?? "LAN"}`
                  : "Clipboard máy này";

            return (
              <div
                key={item.id}
                className="glass-panel flex items-center justify-between gap-3 rounded-xl px-4 py-3 transition hover:border-cyan-500/30"
              >
                <div className="flex min-w-0 items-center gap-3">
                  {item.thumbnail_data_url ? (
                    <img
                      src={item.thumbnail_data_url}
                      alt="clipboard"
                      className="h-11 w-11 shrink-0 rounded-lg border border-slate-700/70 object-cover"
                    />
                  ) : (
                    <div
                      className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${
                        item.direction === "received"
                          ? "bg-cyan-500/15 text-[#00D4FF]"
                          : item.direction === "sent"
                            ? "bg-blue-500/15 text-blue-300"
                            : "bg-slate-800 text-slate-300"
                      }`}
                    >
                      {isImage ? (
                        <ImageIcon className="h-4 w-4" />
                      ) : item.direction === "received" ? (
                        <ArrowDownLeft className="h-4 w-4" />
                      ) : item.direction === "sent" ? (
                        <ArrowUpRight className="h-4 w-4" />
                      ) : (
                        <Clipboard className="h-4 w-4" />
                      )}
                    </div>
                  )}

                  <div className="min-w-0">
                    <p className="line-clamp-2 break-all text-xs font-medium text-slate-100">
                      {item.preview}
                    </p>
                    <p className="mt-1 text-[11px] text-slate-400">
                      {dirLabel} • {formatBytes(item.byte_len)} • {formatTimestamp(item.timestamp)}
                    </p>
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => handleRestore(item.id)}
                    className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800/90 px-2.5 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-cyan-500/20 hover:text-cyan-200"
                  >
                    {copiedId === item.id ? (
                      <Check className="h-3.5 w-3.5 text-emerald-400" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" />
                    )}
                    {copiedId === item.id ? "Đã chép" : "Chép lại"}
                  </button>
                  <button
                    type="button"
                    disabled={onlinePeers.length === 0 || sendingId === item.id}
                    onClick={() => handleResend(item.id)}
                    title={
                      onlinePeers.length === 1
                        ? `Gửi lại tới ${onlinePeers[0].device_name}`
                        : onlinePeers.length > 1
                          ? `Gửi lại tới ${onlinePeers.length} máy`
                          : "Chọn thiết bị trực tuyến để gửi lại"
                    }
                    className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-2.5 py-1.5 text-xs font-medium text-cyan-200 transition hover:bg-cyan-500/25 disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <Send className="h-3.5 w-3.5" />
                    {onlinePeers.length > 1 ? `Gửi (${onlinePeers.length})` : "Gửi"}
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
