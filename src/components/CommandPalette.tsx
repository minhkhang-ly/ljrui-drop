import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  BellOff,
  Clipboard,
  FileUp,
  FolderSync,
  FolderUp,
  History,
  Laptop,
  MessageSquareText,
  Pin,
  QrCode,
  RefreshCw,
  Scissors,
  Search,
  Send,
  Settings,
  X,
} from "lucide-react";
import type { PeerInfo } from "../types";

export interface PaletteCommand {
  id: string;
  label: string;
  hint: string;
  category: string;
  shortcut?: string;
  icon: React.ReactNode;
  run: () => void;
}

interface Props {
  open: boolean;
  peers: PeerInfo[];
  focusMode: boolean;
  onClose: () => void;
  onSelectPeer: (peerId: string) => void;
  onOpenChat: (peerId: string) => void;
  onPickFiles: () => void;
  onPickFolder: () => void;
  onSendClipboard: () => void;
  onStartSnip: () => void;
  onOpenWebDrop: () => void;
  onTriggerSyncAll: () => void;
  onRunBenchmark: () => void;
  onToggleFocusMode: () => void;
  onRescanPeers: () => void;
  onSwitchTab: (tab: "transfer" | "clipboard" | "history" | "settings") => void;
}

export function CommandPalette({
  open,
  peers,
  focusMode,
  onClose,
  onSelectPeer,
  onOpenChat,
  onPickFiles,
  onPickFolder,
  onSendClipboard,
  onStartSnip,
  onOpenWebDrop,
  onTriggerSyncAll,
  onRunBenchmark,
  onToggleFocusMode,
  onRescanPeers,
  onSwitchTab,
}: Props) {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (open) {
      setQuery("");
      setActiveIndex(0);
      setTimeout(() => inputRef.current?.focus(), 10);
    }
  }, [open]);

  const commands = useMemo<PaletteCommand[]>(() => {
    const actions: PaletteCommand[] = [
      {
        id: "send-file",
        label: "Gửi tệp tin tới máy đang chọn",
        hint: "Mở hộp thoại chọn tệp và bắn ngay",
        category: "Thao tác nhanh",
        icon: <FileUp className="h-4 w-4 text-[#00D4FF]" />,
        run: onPickFiles,
      },
      {
        id: "send-folder",
        label: "Gửi thư mục tới máy đang chọn",
        hint: "Truyền nguyên cấu trúc thư mục",
        category: "Thao tác nhanh",
        icon: <FolderUp className="h-4 w-4 text-cyan-300" />,
        run: onPickFolder,
      },
      {
        id: "send-clipboard",
        label: "Gửi Clipboard hiện tại ngay",
        hint: "Gửi nhanh văn bản hoặc ảnh vừa copy",
        category: "Thao tác nhanh",
        shortcut: "Ctrl+Shift+D",
        icon: <Clipboard className="h-4 w-4 text-emerald-300" />,
        run: onSendClipboard,
      },
      {
        id: "snip-screen",
        label: "Chụp & cắt vùng màn hình gửi nhanh",
        hint: "Kéo chọn vùng màn hình và gửi ngay",
        category: "Thao tác nhanh",
        shortcut: "Ctrl+Shift+S",
        icon: <Scissors className="h-4 w-4 text-violet-300" />,
        run: onStartSnip,
      },
      {
        id: "web-drop",
        label: "Mở Web Drop QR (Điện thoại / Trình duyệt)",
        hint: "Quét QR bằng điện thoại để gửi/nhận không cần cài app",
        category: "Công cụ",
        icon: <QrCode className="h-4 w-4 text-[#00D4FF]" />,
        run: onOpenWebDrop,
      },
      {
        id: "sync-now",
        label: "Ép đồng bộ toàn bộ thư mục ngay (Live Folder Sync)",
        hint: "Quét và đồng bộ tất cả cặp thư mục đang bật",
        category: "Công cụ",
        icon: <FolderSync className="h-4 w-4 text-cyan-300" />,
        run: onTriggerSyncAll,
      },
      {
        id: "lan-benchmark",
        label: "Chạy đo băng thông LAN (LAN Benchmark)",
        hint: "Đo RTT, Jitter và thông lượng AES-256-GCM",
        category: "Công cụ",
        icon: <Activity className="h-4 w-4 text-emerald-300" />,
        run: onRunBenchmark,
      },
      {
        id: "focus-mode",
        label: focusMode
          ? "Tắt Chế độ Tập trung (Quiet Mode)"
          : "Bật Chế độ Tập trung (Quiet Mode)",
        hint: "Tắt tạm popup & âm thanh khi thuyết trình",
        category: "Trạng thái",
        icon: <BellOff className="h-4 w-4 text-amber-300" />,
        run: onToggleFocusMode,
      },
      {
        id: "rescan-peers",
        label: "Quét lại thiết bị trên mạng LAN",
        hint: "Gửi tín hiệu tìm kiếm đa card mạng",
        category: "Thiết bị",
        icon: <RefreshCw className="h-4 w-4 text-cyan-300" />,
        run: onRescanPeers,
      },
      {
        id: "tab-transfer",
        label: "Chuyển sang tab Truyền tệp",
        hint: "Màn hình kéo-thả & tiến trình",
        category: "Điều hướng",
        icon: <Send className="h-4 w-4 text-slate-300" />,
        run: () => onSwitchTab("transfer"),
      },
      {
        id: "tab-clipboard",
        label: "Chuyển sang tab Clipboard RAM",
        hint: "Xem bộ đệm 20 mục gần nhất",
        category: "Điều hướng",
        icon: <Clipboard className="h-4 w-4 text-slate-300" />,
        run: () => onSwitchTab("clipboard"),
      },
      {
        id: "tab-history",
        label: "Chuyển sang tab Lịch sử truyền",
        hint: "Các tệp đã gửi/nhận & tải dở",
        category: "Điều hướng",
        icon: <History className="h-4 w-4 text-slate-300" />,
        run: () => onSwitchTab("history"),
      },
      {
        id: "tab-settings",
        label: "Chuyển sang tab Cài đặt",
        hint: "Thư mục lưu, Live Sync, Cập nhật & Bảo mật",
        category: "Điều hướng",
        icon: <Settings className="h-4 w-4 text-slate-300" />,
        run: () => onSwitchTab("settings"),
      },
    ];

    const peerCommands: PaletteCommand[] = peers
      .filter((p) => p.online)
      .flatMap((peer) => {
        const displayName = peer.alias || peer.device_name;
        const badges = [
          "Online",
          peer.pinned ? "Pinned" : null,
          peer.ip,
        ]
          .filter(Boolean)
          .join(" • ");
        return [
          {
            id: `peer-select-${peer.device_id}`,
            label: `Chọn thiết bị: ${displayName}`,
            hint: badges,
            category: "Thiết bị trực tuyến",
            icon: peer.pinned ? (
              <Pin className="h-4 w-4 text-[#00D4FF]" />
            ) : (
              <Laptop className="h-4 w-4 text-emerald-400" />
            ),
            run: () => onSelectPeer(peer.device_id),
          },
          {
            id: `peer-chat-${peer.device_id}`,
            label: `Mở Chat E2EE với ${displayName}`,
            hint: `Hội thoại bảo mật phiên RAM • ${peer.ip}`,
            category: "Thiết bị trực tuyến",
            icon: <MessageSquareText className="h-4 w-4 text-violet-300" />,
            run: () => onOpenChat(peer.device_id),
          },
        ];
      });

    return [...peerCommands, ...actions];
  }, [
    peers,
    focusMode,
    onPickFiles,
    onPickFolder,
    onSendClipboard,
    onStartSnip,
    onOpenWebDrop,
    onTriggerSyncAll,
    onRunBenchmark,
    onToggleFocusMode,
    onRescanPeers,
    onSwitchTab,
    onSelectPeer,
    onOpenChat,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter(
      (cmd) =>
        cmd.label.toLowerCase().includes(q) ||
        cmd.hint.toLowerCase().includes(q) ||
        cmd.category.toLowerCase().includes(q),
    );
  }, [commands, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  if (!open) return null;

  function executeCommand(cmd: PaletteCommand | undefined) {
    if (!cmd) return;
    onClose();
    cmd.run();
  }

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((prev) => (filtered.length > 0 ? (prev + 1) % filtered.length : 0));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((prev) =>
        filtered.length > 0 ? (prev - 1 + filtered.length) % filtered.length : 0,
      );
    } else if (e.key === "Enter") {
      e.preventDefault();
      executeCommand(filtered[activeIndex]);
    }
  }

  return (
    <div
      onClick={onClose}
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/65 px-4 pt-20 backdrop-blur-sm"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleKeyDown}
        className="glass-panel w-full max-w-xl overflow-hidden rounded-2xl border border-cyan-500/30 shadow-2xl"
      >
        <div className="flex items-center gap-2.5 border-b border-slate-800/90 bg-[#060911]/95 px-4 py-3">
          <Search className="h-4 w-4 shrink-0 text-[#00D4FF]" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Tìm nhanh lệnh, thiết bị trực tuyến, đồng bộ, đo LAN..."
            className="min-w-0 flex-1 bg-transparent text-sm text-white placeholder:text-slate-500 focus:outline-none"
          />
          <kbd className="rounded border border-slate-700 bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-400">
            Esc
          </kbd>
          <button
            type="button"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1 text-slate-400 hover:bg-slate-800 hover:text-white"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="max-h-96 overflow-y-auto p-2">
          {filtered.length === 0 ? (
            <p className="py-8 text-center text-xs text-slate-500">
              Không tìm thấy thao tác phù hợp với "{query}".
            </p>
          ) : (
            filtered.map((cmd, idx) => {
              const active = idx === activeIndex;
              return (
                <button
                  key={cmd.id}
                  type="button"
                  onMouseEnter={() => setActiveIndex(idx)}
                  onClick={() => executeCommand(cmd)}
                  className={`flex w-full cursor-pointer items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left transition ${
                    active
                      ? "bg-cyan-500/15 ring-1 ring-cyan-400/40"
                      : "hover:bg-slate-800/60"
                  }`}
                >
                  <div className="flex min-w-0 items-center gap-3">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-slate-900/90">
                      {cmd.icon}
                    </div>
                    <div className="min-w-0">
                      <p className="truncate text-xs font-semibold text-white">{cmd.label}</p>
                      <p className="truncate text-[11px] text-slate-400">{cmd.hint}</p>
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    {cmd.shortcut && (
                      <kbd className="rounded border border-slate-700 bg-slate-800/90 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300">
                        {cmd.shortcut}
                      </kbd>
                    )}
                    <span className="rounded-md bg-slate-800/80 px-1.5 py-0.5 text-[10px] text-slate-400">
                      {cmd.category}
                    </span>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
}
