import { useEffect, useRef, useState } from "react";
import {
  Check,
  Code2,
  Copy,
  ExternalLink,
  FileCode2,
  KeyRound,
  Laptop,
  MessageSquareText,
  Send,
  ShieldCheck,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import {
  detectSmartTextContext,
  formatTimestamp,
  type PeerChatMessage,
  type PeerInfo,
} from "../types";

interface Props {
  open: boolean;
  peer: PeerInfo | null;
  onlinePeers: PeerInfo[];
  messages: PeerChatMessage[];
  sending: boolean;
  onClose: () => void;
  onSelectPeer: (peerId: string) => void;
  onSendMessage: (peerId: string, text: string) => Promise<void>;
  onSendTextAsFile: (peerId: string, fileName: string, content: string) => Promise<void>;
  onClearPeerChat: (peerId: string) => void;
  onOpenExternalUrl: (url: string) => void;
  onNotify: (text: string, kind?: "info" | "error") => void;
}

type Segment =
  | { kind: "text"; content: string }
  | { kind: "code"; content: string; lang: string }
  | { kind: "url"; content: string };

function parseMessageSegments(raw: string): Segment[] {
  const segments: Segment[] = [];
  const codeBlockRe = /```([a-zA-Z0-9_-]*)\n?([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;

  const pushTextWithUrls = (txt: string) => {
    const urlRe = /(https?:\/\/[^\s<>()]+)/gi;
    let uLast = 0;
    let uMatch: RegExpExecArray | null;
    while ((uMatch = urlRe.exec(txt)) !== null) {
      if (uMatch.index > uLast) {
        segments.push({ kind: "text", content: txt.slice(uLast, uMatch.index) });
      }
      segments.push({ kind: "url", content: uMatch[0] });
      uLast = uMatch.index + uMatch[0].length;
    }
    if (uLast < txt.length) {
      segments.push({ kind: "text", content: txt.slice(uLast) });
    }
  };

  while ((match = codeBlockRe.exec(raw)) !== null) {
    if (match.index > lastIndex) {
      pushTextWithUrls(raw.slice(lastIndex, match.index));
    }
    segments.push({
      kind: "code",
      lang: match[1] || "code",
      content: match[2].replace(/\n$/, ""),
    });
    lastIndex = match.index + match[0].length;
  }

  if (lastIndex < raw.length) {
    pushTextWithUrls(raw.slice(lastIndex));
  }

  return segments.length > 0 ? segments : [{ kind: "text", content: raw }];
}

export function PeerChatDrawer({
  open,
  peer,
  onlinePeers,
  messages,
  sending,
  onClose,
  onSelectPeer,
  onSendMessage,
  onSendTextAsFile,
  onClearPeerChat,
  onOpenExternalUrl,
  onNotify,
}: Props) {
  const [draft, setDraft] = useState("");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const bottomRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (open) {
      bottomRef.current?.scrollIntoView({ behavior: "smooth" });
    }
  }, [open, messages.length, peer?.device_id]);

  if (!open) return null;

  async function copyText(id: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1500);
    } catch {
      onNotify("Không thể copy nội dung", "error");
    }
  }

  async function submit() {
    const trimmed = draft.trim();
    if (!trimmed || !peer || !peer.online || sending) return;
    setDraft("");
    await onSendMessage(peer.device_id, trimmed);
  }

  return (
    <div
      onClick={onClose}
      className="fixed inset-0 z-50 flex justify-end bg-black/55 backdrop-blur-[2px]"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="flex h-full w-full max-w-md flex-col border-l border-slate-800/90 bg-[#080D19] shadow-2xl"
      >
        {/* Header */}
        <div className="flex items-center justify-between gap-2 border-b border-slate-800/80 bg-[#05080F] px-4 py-3">
          <div className="flex min-w-0 items-center gap-2.5">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-violet-500/15 text-violet-300">
              <MessageSquareText className="h-4.5 w-4.5" />
            </div>
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <h3 className="truncate text-sm font-bold text-white">
                  {peer ? peer.alias || peer.device_name : "Trao đổi nhanh E2EE"}
                </h3>
                <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/12 px-1.5 py-0.5 text-[10px] font-medium text-emerald-300">
                  <ShieldCheck className="h-2.5 w-2.5" />
                  RAM
                </span>
              </div>
              <p className="truncate font-mono text-[10px] text-slate-400">
                {peer
                  ? `${peer.ip}:${peer.tcp_port} • ${peer.online ? "Trực tuyến" : "Ngoại tuyến"}`
                  : "Chọn thiết bị để nhắn nhanh"}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {peer && messages.length > 0 && (
              <button
                type="button"
                onClick={() => onClearPeerChat(peer.device_id)}
                title="Xóa hội thoại phiên hiện tại"
                className="cursor-pointer rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
              >
                <Trash2 className="h-4 w-4" />
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              className="cursor-pointer rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-white"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Peer Switcher Bar */}
        {onlinePeers.length > 1 && (
          <div className="flex gap-1.5 overflow-x-auto border-b border-slate-800/70 bg-[#060911] px-3 py-2">
            {onlinePeers.map((p) => {
              const active = p.device_id === peer?.device_id;
              return (
                <button
                  key={p.device_id}
                  type="button"
                  onClick={() => onSelectPeer(p.device_id)}
                  className={`inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg px-2.5 py-1 text-[11px] font-medium transition ${
                    active
                      ? "bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-400/40"
                      : "bg-slate-800/70 text-slate-400 hover:text-white"
                  }`}
                >
                  <Laptop className="h-3 w-3" />
                  {p.alias || p.device_name}
                </button>
              );
            })}
          </div>
        )}

        {/* Messages Thread */}
        <div className="flex-1 space-y-3 overflow-y-auto p-4">
          {!peer ? (
            <div className="flex h-full items-center justify-center text-center text-xs text-slate-500">
              Chọn một thiết bị ở cột trái để mở luồng chat E2EE.
            </div>
          ) : messages.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center px-6 text-center text-xs text-slate-500">
              <MessageSquareText className="mb-2 h-8 w-8 text-violet-400/50" />
              <p className="font-medium text-slate-300">
                Chưa có tin nhắn với {peer.alias || peer.device_name}
              </p>
              <p className="mt-1 text-[11px]">
                Tin nhắn, link và khối code (```) chỉ lưu trên RAM trong phiên làm việc, mã hóa
                AES-256-GCM đầu cuối.
              </p>
            </div>
          ) : (
            messages.map((msg) => {
              const isSent = msg.direction === "sent";
              const segments = parseMessageSegments(msg.text);
              const smartCtx = detectSmartTextContext(msg.text);
              return (
                <div
                  key={msg.id}
                  className={`flex flex-col ${isSent ? "items-end" : "items-start"}`}
                >
                  <div
                    className={`max-w-[90%] rounded-2xl border px-3.5 py-2.5 text-xs ${
                      isSent
                        ? "border-cyan-500/35 bg-cyan-500/12 text-slate-100"
                        : "border-violet-500/35 bg-violet-500/12 text-slate-100"
                    }`}
                  >
                    <div className="space-y-1.5 break-words whitespace-pre-wrap">
                      {segments.map((seg, idx) => {
                        if (seg.kind === "code") {
                          const codeCopyKey = `${msg.id}-code-${idx}`;
                          return (
                            <div
                              key={idx}
                              className="overflow-hidden rounded-xl border border-slate-700/80 bg-[#05080F]"
                            >
                              <div className="flex items-center justify-between border-b border-slate-800 px-2.5 py-1 text-[10px] text-slate-400">
                                <span className="inline-flex items-center gap-1 font-mono">
                                  <Code2 className="h-3 w-3 text-[#00D4FF]" />
                                  {seg.lang}
                                </span>
                                <div className="flex items-center gap-1">
                                  <button
                                    type="button"
                                    onClick={() => void copyText(codeCopyKey, seg.content)}
                                    className="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 text-cyan-300 hover:bg-slate-800"
                                  >
                                    {copiedId === codeCopyKey ? (
                                      <Check className="h-3 w-3 text-emerald-400" />
                                    ) : (
                                      <Copy className="h-3 w-3" />
                                    )}
                                    {copiedId === codeCopyKey ? "Đã copy" : "Copy code"}
                                  </button>
                                  {peer?.online && (
                                    <button
                                      type="button"
                                      onClick={() =>
                                        void onSendTextAsFile(
                                          peer.device_id,
                                          seg.lang && seg.lang !== "code"
                                            ? `snippet.${seg.lang}`
                                            : "snippet.code",
                                          seg.content,
                                        )
                                      }
                                      className="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-0.5 text-emerald-300 hover:bg-slate-800"
                                    >
                                      <FileCode2 className="h-3 w-3" />
                                      Gửi file
                                    </button>
                                  )}
                                </div>
                              </div>
                              <pre className="overflow-x-auto p-2.5 font-mono text-[11px] text-cyan-100">
                                <code>{seg.content}</code>
                              </pre>
                            </div>
                          );
                        }
                        if (seg.kind === "url") {
                          return (
                            <span key={idx} className="inline-flex flex-wrap items-center gap-1">
                              <span className="font-mono text-cyan-300 underline break-all">
                                {seg.content}
                              </span>
                              <button
                                type="button"
                                onClick={() => onOpenExternalUrl(seg.content)}
                                className="inline-flex cursor-pointer items-center gap-0.5 rounded bg-cyan-500/20 px-1.5 py-0.5 text-[10px] font-semibold text-cyan-200 hover:bg-cyan-500/30"
                              >
                                <ExternalLink className="h-2.5 w-2.5" />
                                Mở
                              </button>
                            </span>
                          );
                        }
                        return <span key={idx}>{seg.content}</span>;
                      })}
                    </div>

                    {/* Smart Context Actions (OTP / Command / File Export) */}
                    {(smartCtx.otpOrToken || smartCtx.shortCommand || (smartCtx.isCodeOrLong && peer?.online)) && (
                      <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t border-slate-700/40 pt-1.5">
                        {smartCtx.otpOrToken && (
                          <button
                            type="button"
                            onClick={() => {
                              void copyText(`${msg.id}-otp`, smartCtx.otpOrToken!);
                              onNotify(`Đã copy mã ${smartCtx.otpOrToken} vào Clipboard`);
                            }}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-emerald-500/20 px-2 py-0.5 text-[10px] font-semibold text-emerald-200 hover:bg-emerald-500/30"
                          >
                            <KeyRound className="h-2.5 w-2.5" />
                            Copy mã {smartCtx.otpOrToken}
                          </button>
                        )}
                        {smartCtx.shortCommand && (
                          <button
                            type="button"
                            onClick={() => {
                              void copyText(`${msg.id}-cmd`, smartCtx.shortCommand!);
                              onNotify("Đã copy lệnh vào Clipboard — sẵn sàng dán Terminal");
                            }}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-amber-500/20 px-2 py-0.5 text-[10px] font-semibold text-amber-200 hover:bg-amber-500/30"
                          >
                            <Terminal className="h-2.5 w-2.5" />
                            Copy lệnh dùng ngay
                          </button>
                        )}
                        {smartCtx.isCodeOrLong && peer?.online && (
                          <button
                            type="button"
                            onClick={() =>
                              void onSendTextAsFile(
                                peer.device_id,
                                smartCtx.suggestedFilename,
                                msg.text,
                              )
                            }
                            className="inline-flex cursor-pointer items-center gap-1 rounded-md bg-cyan-500/18 px-2 py-0.5 text-[10px] font-semibold text-cyan-200 hover:bg-cyan-500/28"
                          >
                            <FileCode2 className="h-2.5 w-2.5" />
                            Gửi thành {smartCtx.suggestedFilename}
                          </button>
                        )}
                      </div>
                    )}

                    <div className="mt-1.5 flex items-center justify-between gap-3 text-[10px] text-slate-400">
                      <span>{formatTimestamp(msg.timestamp)}</span>
                      <button
                        type="button"
                        onClick={() => void copyText(msg.id, msg.text)}
                        className="inline-flex cursor-pointer items-center gap-1 text-slate-400 hover:text-cyan-300"
                      >
                        {copiedId === msg.id ? (
                          <Check className="h-2.5 w-2.5 text-emerald-400" />
                        ) : (
                          <Copy className="h-2.5 w-2.5" />
                        )}
                        {copiedId === msg.id ? "Đã copy" : "Copy"}
                      </button>
                    </div>
                  </div>
                </div>
              );
            })
          )}
          <div ref={bottomRef} />
        </div>

        {/* Input Box */}
        <div className="border-t border-slate-800/80 bg-[#05080F] p-3">
          <div className="flex items-end gap-2">
            <textarea
              rows={2}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void submit();
                }
              }}
              placeholder={
                peer?.online
                  ? "Nhập tin nhắn, link hoặc khối ```code``` (Enter gửi, Shift+Enter xuống dòng)..."
                  : "Thiết bị chưa trực tuyến..."
              }
              disabled={!peer || !peer.online || sending}
              className="min-w-0 flex-1 resize-none rounded-xl border border-slate-700/80 bg-[#0B101D] px-3 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none disabled:opacity-50"
            />
            <button
              type="button"
              disabled={!peer || !peer.online || !draft.trim() || sending}
              onClick={() => void submit()}
              className="inline-flex h-10 shrink-0 cursor-pointer items-center justify-center gap-1.5 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3.5 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
            >
              <Send className="h-3.5 w-3.5" />
              Gửi
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
