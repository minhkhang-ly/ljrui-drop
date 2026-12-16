import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Check,
  Clipboard,
  Clock,
  Copy,
  FilePlus,
  Lock,
  QrCode,
  RefreshCw,
  Send,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Trash2,
  UploadCloud,
  X,
} from "lucide-react";
import {
  formatBytes,
  formatTimestamp,
  type WebDropDeviceRequest,
  type WebDropFile,
  type WebDropReceivedNotice,
  type WebDropRememberedDevice,
  type WebDropSessionInfo,
} from "../types";

interface Props {
  onClose: () => void;
  onNotify: (text: string, kind?: "info" | "error") => void;
}

function formatCountdown(secs: number): string {
  const clamped = Math.max(0, Math.floor(secs));
  const m = Math.floor(clamped / 60);
  const s = clamped % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function WebDropModal({ onClose, onNotify }: Props) {
  const [session, setSession] = useState<WebDropSessionInfo | null>(null);
  const [files, setFiles] = useState<WebDropFile[]>([]);
  const [devices, setDevices] = useState<WebDropDeviceRequest[]>([]);
  const [rememberedDevices, setRememberedDevices] = useState<WebDropRememberedDevice[]>([]);
  const [received, setReceived] = useState<WebDropReceivedNotice[]>([]);
  const [clipText, setClipText] = useState("");
  const [sendingClip, setSendingClip] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [expired, setExpired] = useState(false);
  const [remainingSecs, setRemainingSecs] = useState(600);
  const [useHttps, setUseHttps] = useState(false);

  const startNewSession = useCallback(
    async (keepPaths: string[] = [], httpsMode = useHttps) => {
      setLoading(true);
      setError(null);
      setExpired(false);
      setDevices([]);
      try {
        const info = await invoke<WebDropSessionInfo>("start_web_drop", {
          sharedPaths: keepPaths,
          useHttps: httpsMode,
        });
        setSession(info);
        setFiles(info.files);
        const [clipInit, remList] = await Promise.all([
          invoke<string>("get_web_drop_clipboard").catch(() => ""),
          invoke<WebDropRememberedDevice[]>("get_web_drop_remembered_devices").catch(() => []),
        ]);
        if (clipInit) setClipText(clipInit);
        setRememberedDevices(remList);
        const nowSecs = Math.floor(Date.now() / 1000);
        setRemainingSecs(Math.max(0, info.expires_at - nowSecs));
        setLoading(false);
      } catch (err) {
        setError(String(err));
        setLoading(false);
      }
    },
    [useHttps],
  );

  useEffect(() => {
    let active = true;
    const unsubs: Array<() => void> = [];

    (async () => {
      await startNewSession([], false);
      if (!active) {
        void invoke("stop_web_drop");
        return;
      }

      unsubs.push(
        await listen<WebDropReceivedNotice>("ljruidrop://web-drop-received", (e) => {
          setReceived((prev) => [e.payload, ...prev]);
        }),
      );
      unsubs.push(
        await listen<WebDropDeviceRequest[]>("ljruidrop://web-drop-devices", (e) => {
          setDevices(e.payload);
          void invoke<WebDropRememberedDevice[]>("get_web_drop_remembered_devices")
            .then(setRememberedDevices)
            .catch(() => {});
        }),
      );
      unsubs.push(
        await listen<string>("ljruidrop://web-drop-clipboard", (e) => {
          setClipText(e.payload);
          onNotify("Web Drop: Đã nhận Clipboard mới từ điện thoại");
        }),
      );
      unsubs.push(
        await listen<boolean>("ljruidrop://web-drop-expired", () => {
          setExpired(true);
          setRemainingSecs(0);
        }),
      );
    })();

    return () => {
      active = false;
      unsubs.forEach((fn) => fn());
      void invoke("stop_web_drop");
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Live 1s countdown for 10-minute anti-hijack expiry
  useEffect(() => {
    if (!session || expired) return;
    const timer = setInterval(() => {
      const left = Math.max(0, session.expires_at - Math.floor(Date.now() / 1000));
      setRemainingSecs(left);
      if (left <= 0) {
        setExpired(true);
      }
    }, 1000);
    return () => clearInterval(timer);
  }, [session, expired]);

  async function handleAddFiles() {
    if (expired) return;
    const picked = await open({
      multiple: true,
      directory: false,
      title: "Chọn tệp chia sẻ cho điện thoại tải về",
    });
    if (!picked) return;
    const paths = Array.isArray(picked) ? picked : [picked];
    try {
      const updated = await invoke<WebDropFile[]>("add_web_drop_files", { paths });
      setFiles(updated);
    } catch (err) {
      onNotify(`Không thể thêm tệp chia sẻ: ${String(err)}`, "error");
    }
  }

  async function handleDeviceDecision(deviceKey: string, approve: boolean) {
    try {
      const updated = await invoke<WebDropDeviceRequest[]>("respond_web_drop_device", {
        deviceKey,
        approve,
      });
      setDevices(updated);
      onNotify(
        approve
          ? `Đã chấp nhận thiết bị ${deviceKey}`
          : `Đã chặn thiết bị ${deviceKey}`,
        approve ? "info" : "error",
      );
    } catch (err) {
      onNotify(`Lỗi xác nhận thiết bị: ${String(err)}`, "error");
    }
  }

  async function handleCopyUrl() {
    if (!session) return;
    try {
      await navigator.clipboard.writeText(session.url);
      setCopied(true);
      onNotify("Đã copy link Web Drop");
      setTimeout(() => setCopied(false), 1800);
    } catch {
      onNotify("Không thể copy URL", "error");
    }
  }

  async function handlePushClipboard() {
    if (expired || sendingClip) return;
    setSendingClip(true);
    try {
      await invoke("set_web_drop_clipboard", { text: clipText });
      onNotify("Đã cập nhật Clipboard cho trang Web Drop điện thoại");
    } catch (err) {
      onNotify(`Lỗi cập nhật Clipboard: ${String(err)}`, "error");
    } finally {
      setSendingClip(false);
    }
  }

  async function handleRevokeRemembered(browserId: string) {
    try {
      const next = await invoke<WebDropRememberedDevice[]>("revoke_web_drop_remembered_device", {
        browserId,
      });
      setRememberedDevices(next);
      onNotify("Đã thu hồi quyền ghi nhớ 24h của trình duyệt");
    } catch (err) {
      onNotify(`Lỗi thu hồi: ${String(err)}`, "error");
    }
  }

  const pendingDevices = devices.filter((d) => d.status === "pending");

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-md">
      <div className="glass-panel flex max-h-[90vh] w-full max-w-3xl flex-col overflow-hidden rounded-2xl shadow-2xl">
        {/* Header */}
        <div className="flex items-center justify-between border-b border-slate-800/80 px-5 py-4">
          <div className="flex items-center gap-2.5">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-cyan-500/15 text-[#00D4FF]">
              <QrCode className="h-5 w-5" />
            </div>
            <div>
              <div className="flex items-center gap-2">
                <h3 className="text-base font-semibold text-white">
                  Web Drop qua mã QR (Chống chiếm phiên)
                </h3>
                {session && !loading && (
                  <span
                    className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-[11px] font-semibold tabular-nums ${
                      expired
                        ? "bg-rose-500/20 text-rose-300"
                        : remainingSecs <= 60
                          ? "bg-amber-500/20 text-amber-300"
                          : "bg-cyan-500/15 text-cyan-300"
                    }`}
                  >
                    <Clock className="h-3 w-3" />
                    {expired ? "Hết hạn" : formatCountdown(remainingSecs)}
                  </span>
                )}
              </div>
              <p className="text-[11px] text-slate-400">
                Tự hủy phiên sau 10 phút • Mọi điện thoại quét QR đều cần bạn bấm Chấp nhận trên PC
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="cursor-pointer rounded-lg p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-white"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        <div className="overflow-y-auto p-5">
          {loading ? (
            <div className="py-12 text-center text-xs text-slate-400">
              Đang khởi động máy chủ Web Drop trên cổng 47823...
            </div>
          ) : error ? (
            <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-xs text-rose-300">
              Không thể mở Web Drop: {error}
            </div>
          ) : (
            session && (
              <div className="space-y-4">
                {/* Pending Device Approval Banner (Anti-Hijack) */}
                {pendingDevices.length > 0 && (
                  <div className="rounded-2xl border border-amber-400/45 bg-amber-500/10 p-3.5">
                    <div className="mb-2 flex items-center gap-2 text-xs font-semibold text-amber-200">
                      <ShieldAlert className="h-4 w-4 text-amber-400" />
                      Thiết bị mới đang chờ bạn phê duyệt ({pendingDevices.length})
                    </div>
                    <div className="space-y-2">
                      {pendingDevices.map((dev) => (
                        <div
                          key={dev.device_key}
                          className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-500/25 bg-[#060911]/90 px-3 py-2 text-xs"
                        >
                          <div className="min-w-0">
                            <p className="font-semibold text-white">{dev.device_label}</p>
                            <p className="font-mono text-[11px] text-amber-300">{dev.ip}</p>
                          </div>
                          <div className="flex items-center gap-1.5">
                            <button
                              type="button"
                              onClick={() => handleDeviceDecision(dev.device_key, false)}
                              className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800 px-3 py-1.5 text-xs font-medium text-rose-300 transition hover:bg-rose-500/20"
                            >
                              <X className="h-3.5 w-3.5" />
                              Từ chối
                            </button>
                            <button
                              type="button"
                              onClick={() => handleDeviceDecision(dev.device_key, true)}
                              className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-1.5 text-xs font-semibold text-slate-950 transition hover:brightness-110"
                            >
                              <Check className="h-3.5 w-3.5" />
                              Chấp nhận
                            </button>
                          </div>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                <div className="grid grid-cols-1 gap-5 md:grid-cols-2">
                  {/* Left: QR + URL + Connected Devices */}
                  <div className="flex flex-col items-center rounded-2xl border border-slate-800/90 bg-[#060911]/85 p-4 text-center">
                    <div className="relative rounded-xl bg-white p-2.5 shadow-lg">
                      <img
                        src={`data:image/svg+xml;utf8,${encodeURIComponent(session.qr_svg)}`}
                        alt="QR Web Drop"
                        className={`h-44 w-44 transition ${expired ? "opacity-20 blur-[2px]" : ""}`}
                      />
                      {expired && (
                        <div className="absolute inset-0 flex flex-col items-center justify-center rounded-xl bg-slate-950/75 p-3">
                          <p className="text-xs font-semibold text-rose-300">
                            Phiên QR đã hết hạn (10 phút)
                          </p>
                          <button
                            type="button"
                            onClick={() => startNewSession(files.map((f) => f.path))}
                            className="mt-2 inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-1.5 text-xs font-semibold text-slate-950"
                          >
                            <RefreshCw className="h-3.5 w-3.5" />
                            Tạo mã QR mới
                          </button>
                        </div>
                      )}
                    </div>

                    <p className="mt-3 flex items-center gap-1.5 text-xs font-medium text-cyan-300">
                      <Smartphone className="h-3.5 w-3.5" />
                      Token 128-bit • Tự hủy 10p • TCP :{session.port}
                    </p>

                    <div className="mt-2 flex w-full items-center gap-1.5 rounded-xl border border-slate-800 bg-[#0B101D] px-2.5 py-2">
                      <code className="min-w-0 flex-1 truncate font-mono text-[11px] text-slate-300">
                        {session.url}
                      </code>
                      <button
                        type="button"
                        disabled={expired}
                        onClick={handleCopyUrl}
                        className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-2.5 py-1 text-[11px] font-medium text-cyan-300 hover:bg-cyan-500/25 disabled:opacity-40"
                      >
                        {copied ? <Check className="h-3 w-3" /> : <Copy className="h-3 w-3" />}
                        {copied ? "Đã copy" : "Copy"}
                      </button>
                    </div>

                    {/* HTTP / HTTPS Mode Switcher */}
                    <div className="mt-2.5 flex w-full flex-col gap-1.5 rounded-xl border border-slate-800/90 bg-[#0B101D]/80 p-2.5 text-left">
                      <div className="flex items-center justify-between gap-2">
                        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-slate-200">
                          <Lock className={`h-3.5 w-3.5 ${useHttps ? "text-emerald-400" : "text-slate-400"}`} />
                          {useHttps ? "HTTPS Tự ký (Clipboard & Share PWA)" : "HTTP Cục bộ (Mặc định)"}
                        </span>
                        <button
                          type="button"
                          onClick={() => {
                            const next = !useHttps;
                            setUseHttps(next);
                            void startNewSession(
                              files.map((f) => f.path),
                              next,
                            );
                          }}
                          className={`cursor-pointer rounded-lg px-2.5 py-1 text-[11px] font-semibold transition ${
                            useHttps
                              ? "bg-emerald-500/20 text-emerald-300 hover:bg-emerald-500/30"
                              : "bg-cyan-500/15 text-cyan-300 hover:bg-cyan-500/25"
                          }`}
                        >
                          {useHttps ? "Chuyển HTTP" : "Bật HTTPS"}
                        </button>
                      </div>
                      <p className="text-[10px] text-slate-400">
                        {useHttps
                          ? "Đã mở khóa Clipboard 1 chạm & Web Share Target. Trên điện thoại bấm Tiếp tục (hoặc tải chứng chỉ .crt)."
                          : "Bật HTTPS nếu cần nút Dán Clipboard 1 chạm trên iOS/Android hoặc cài PWA Share Target."}
                      </p>
                      {session.is_https && (
                        <button
                          type="button"
                          onClick={() => {
                            const certUrl = `${session.url.split("/?")[0]}/ca.crt?token=${session.token}`;
                            void invoke("open_external_url", { url: certUrl });
                          }}
                          className="self-start cursor-pointer text-[10px] font-semibold text-cyan-300 hover:underline"
                        >
                          Tải chứng chỉ tự ký (ljruidrop-lan.crt)
                        </button>
                      )}
                    </div>

                    {/* Device Access Log */}
                    {devices.length > 0 && (
                      <div className="mt-3 w-full rounded-xl border border-slate-800/80 bg-[#0B101D]/70 p-2.5 text-left">
                        <p className="mb-1.5 flex items-center gap-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
                          <ShieldCheck className="h-3 w-3 text-emerald-400" />
                          Thiết bị đã quét ({devices.length})
                        </p>
                        <div className="max-h-24 space-y-1 overflow-y-auto">
                          {devices.map((d) => (
                            <div
                              key={d.device_key}
                              className="flex items-center justify-between gap-2 text-[11px]"
                            >
                              <span className="truncate text-slate-300">
                                {d.device_label}{" "}
                                <span className="font-mono text-slate-500">({d.ip})</span>
                              </span>
                              <div className="flex shrink-0 items-center gap-1.5">
                                <span
                                  className={`rounded-full px-1.5 py-0.5 text-[10px] font-medium ${
                                    d.status === "approved"
                                      ? "bg-emerald-500/15 text-emerald-300"
                                      : d.status === "denied"
                                        ? "bg-rose-500/15 text-rose-300"
                                        : "bg-amber-500/15 text-amber-300"
                                  }`}
                                >
                                  {d.status === "approved"
                                    ? "Đã duyệt"
                                    : d.status === "denied"
                                      ? "Đã chặn"
                                      : "Chờ duyệt"}
                                </span>
                                {d.status === "approved" && (
                                  <button
                                    type="button"
                                    onClick={() => handleDeviceDecision(d.device_key, false)}
                                    className="cursor-pointer text-[10px] text-rose-400 hover:underline"
                                  >
                                    Thu hồi
                                  </button>
                                )}
                              </div>
                            </div>
                          ))}
                        </div>
                      </div>
                    )}

                    {/* 24h Remembered Browsers */}
                    <div className="mt-3 w-full rounded-xl border border-slate-800/80 bg-[#0B101D]/70 p-2.5 text-left">
                      <div className="mb-1.5 flex items-center justify-between">
                        <p className="flex items-center gap-1 text-[10px] font-semibold tracking-wider text-slate-400 uppercase">
                          <ShieldCheck className="h-3 w-3 text-cyan-400" />
                          Trình duyệt ghi nhớ 24h ({rememberedDevices.length})
                        </p>
                        <button
                          type="button"
                          onClick={() =>
                            void invoke<WebDropRememberedDevice[]>("get_web_drop_remembered_devices")
                              .then(setRememberedDevices)
                              .catch(() => {})
                          }
                          className="cursor-pointer text-[10px] text-cyan-300 hover:underline"
                        >
                          Làm mới
                        </button>
                      </div>
                      {rememberedDevices.length === 0 ? (
                        <p className="text-[11px] text-slate-500">
                          Chưa có trình duyệt nào được ghi nhớ 24h.
                        </p>
                      ) : (
                        <div className="max-h-24 space-y-1 overflow-y-auto">
                          {rememberedDevices.map((rem) => (
                            <div
                              key={rem.browser_id}
                              className="flex items-center justify-between gap-2 text-[11px]"
                            >
                              <span className="truncate text-slate-300">
                                {rem.device_label}{" "}
                                <span className="text-[10px] text-slate-500">
                                  (đến {formatTimestamp(rem.expires_at)})
                                </span>
                              </span>
                              <button
                                type="button"
                                onClick={() => handleRevokeRemembered(rem.browser_id)}
                                className="inline-flex shrink-0 cursor-pointer items-center gap-0.5 text-[10px] text-rose-400 hover:underline"
                              >
                                <Trash2 className="h-3 w-3" />
                                Thu hồi
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>

                  {/* Right: Shared files & Live mobile uploads */}
                  <div className="flex flex-col gap-4">
                    <div className="rounded-2xl border border-slate-800/90 bg-[#060911]/80 p-3.5">
                      <div className="mb-2.5 flex items-center justify-between gap-2">
                        <span className="text-xs font-semibold text-white">
                          Tệp mở cho điện thoại tải ({files.length})
                        </span>
                        <button
                          type="button"
                          disabled={expired}
                          onClick={handleAddFiles}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-2.5 py-1 text-[11px] font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-40"
                        >
                          <FilePlus className="h-3.5 w-3.5" />
                          + Thêm file
                        </button>
                      </div>
                      {files.length === 0 ? (
                        <p className="text-[11px] text-slate-500">
                          Chưa chọn tệp nào. Bấm "+ Thêm file" để điện thoại tải về sau khi được
                          duyệt.
                        </p>
                      ) : (
                        <div className="max-h-32 space-y-1.5 overflow-y-auto pr-1">
                          {files.map((f) => (
                            <div
                              key={f.index}
                              className="flex items-center justify-between gap-2 rounded-lg bg-[#0B101D] px-2.5 py-1.5 text-xs"
                            >
                              <span className="truncate text-slate-200">{f.name}</span>
                              <span className="shrink-0 font-mono text-[10px] text-slate-400">
                                {formatBytes(f.size)}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>

                    <div className="rounded-2xl border border-slate-800/90 bg-[#060911]/80 p-3.5">
                      <div className="mb-2 flex items-center justify-between gap-2">
                        <span className="flex items-center gap-1.5 text-xs font-semibold text-white">
                          <Clipboard className="h-3.5 w-3.5 text-[#00D4FF]" />
                          Clipboard 2 chiều (PC ↔ Điện thoại)
                        </span>
                      </div>
                      <textarea
                        value={clipText}
                        onChange={(e) => setClipText(e.target.value)}
                        placeholder="Nhập hoặc dán text để đẩy xuống điện thoại..."
                        rows={2}
                        className="w-full resize-none rounded-xl border border-slate-800 bg-[#0B101D] p-2.5 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
                      />
                      <div className="mt-2 flex justify-end">
                        <button
                          type="button"
                          disabled={expired || sendingClip}
                          onClick={handlePushClipboard}
                          className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-3 py-1.5 text-[11px] font-semibold text-cyan-200 transition hover:bg-cyan-500/25 disabled:opacity-40"
                        >
                          <Send className="h-3 w-3" />
                          Đẩy xuống trang Web Drop
                        </button>
                      </div>
                    </div>

                    <div className="flex-1 rounded-2xl border border-slate-800/90 bg-[#060911]/80 p-3.5">
                      <div className="mb-2 flex items-center gap-1.5 text-xs font-semibold text-white">
                        <UploadCloud className="h-3.5 w-3.5 text-emerald-400" />
                        Đã nhận từ điện thoại ({received.length})
                      </div>
                      {received.length === 0 ? (
                        <p className="text-[11px] text-slate-500">
                          Ảnh/video gửi từ điện thoại đã phê duyệt sẽ streaming trực tiếp xuống ổ
                          đĩa và hiện ở đây.
                        </p>
                      ) : (
                        <div className="max-h-36 space-y-1.5 overflow-y-auto pr-1">
                          {received.map((item, idx) => (
                            <div
                              key={`${item.saved_path}-${idx}`}
                              className="flex items-center justify-between gap-2 rounded-lg border border-emerald-500/20 bg-emerald-500/10 px-2.5 py-1.5 text-xs"
                            >
                              <span className="truncate font-medium text-emerald-200">
                                {item.file_name}
                              </span>
                              <span className="shrink-0 font-mono text-[10px] text-emerald-300">
                                {formatBytes(item.size)}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  </div>
                </div>
              </div>
            )
          )}
        </div>
      </div>
    </div>
  );
}
