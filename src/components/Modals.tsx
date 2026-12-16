import { useState } from "react";
import { Check, DownloadCloud, File, KeyRound, ShieldCheck, X } from "lucide-react";
import { formatBytes, type AppUpdateReadyEvent, type IncomingOfferEvent } from "../types";

export function PairingPinDisplayModal({
  peerName,
  pin,
  onClose,
}: {
  peerName: string;
  pin: string;
  onClose: () => void;
}) {
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm">
      <div className="glass-panel w-full max-w-sm rounded-2xl p-6 text-center shadow-2xl">
        <div className="mx-auto mb-3 flex h-12 w-12 items-center justify-center rounded-full bg-cyan-500/15 text-[#00D4FF]">
          <ShieldCheck className="h-6 w-6" />
        </div>
        <h3 className="text-lg font-semibold text-white">Yêu cầu ghép đôi (TOFU)</h3>
        <p className="mt-1 text-xs text-slate-400">
          Nhập mã PIN 6 số dưới đây trên máy <span className="font-medium text-slate-200">{peerName}</span>
        </p>

        <div className="my-5 rounded-xl border border-cyan-500/30 bg-[#090D16] py-4 font-mono text-4xl font-bold tracking-[0.35em] text-[#00D4FF]">
          {pin}
        </div>

        <p className="mb-4 text-[11px] text-slate-400">
          Mã có hiệu lực trong 2 phút. Hai thiết bị sẽ lưu khóa công khai Ed25519 của nhau.
        </p>
        <button
          onClick={onClose}
          className="w-full cursor-pointer rounded-xl bg-slate-800 py-2.5 text-sm font-medium text-slate-200 transition hover:bg-slate-700"
        >
          Đóng
        </button>
      </div>
    </div>
  );
}

export function PairingPinInputModal({
  peerName,
  onConfirm,
  onCancel,
  error,
  busy,
}: {
  peerName: string;
  onConfirm: (pin: string) => void;
  onCancel: () => void;
  error: string | null;
  busy: boolean;
}) {
  const [pin, setPin] = useState("");

  function submit(e: React.FormEvent) {
    e.preventDefault();
    if (pin.trim().length === 6) {
      onConfirm(pin.trim());
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm">
      <form onSubmit={submit} className="glass-panel w-full max-w-sm rounded-2xl p-6 shadow-2xl">
        <div className="mb-3 flex items-center justify-between">
          <div className="flex items-center gap-2.5">
            <KeyRound className="h-5 w-5 text-[#00D4FF]" />
            <h3 className="text-base font-semibold text-white">Nhập mã PIN ghép đôi</h3>
          </div>
          <button
            type="button"
            onClick={onCancel}
            className="cursor-pointer rounded-lg p-1 text-slate-400 hover:bg-slate-800 hover:text-white"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <p className="mb-4 text-xs text-slate-400">
          Nhập 6 chữ số đang hiển thị trên <span className="font-medium text-slate-200">{peerName}</span>
        </p>

        <input
          type="text"
          inputMode="numeric"
          maxLength={6}
          autoFocus
          value={pin}
          onChange={(e) => setPin(e.target.value.replace(/\D/g, "").slice(0, 6))}
          placeholder="••••••"
          className="mb-3 w-full rounded-xl border border-slate-700 bg-[#090D16] px-4 py-3 text-center font-mono text-2xl font-bold tracking-[0.4em] text-[#00D4FF] outline-none focus:border-[#00D4FF]"
        />

        {error && <p className="mb-3 text-xs text-rose-400">{error}</p>}

        <div className="flex gap-2.5">
          <button
            type="button"
            onClick={onCancel}
            className="flex-1 cursor-pointer rounded-xl bg-slate-800 py-2.5 text-sm font-medium text-slate-300 hover:bg-slate-700"
          >
            Hủy
          </button>
          <button
            type="submit"
            disabled={pin.length !== 6 || busy}
            className="flex-1 cursor-pointer rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] py-2.5 text-sm font-semibold text-slate-950 transition disabled:cursor-not-allowed disabled:opacity-40"
          >
            {busy ? "Đang xác nhận..." : "Xác nhận"}
          </button>
        </div>
      </form>
    </div>
  );
}

export function IncomingOfferModal({
  offer,
  onRespond,
}: {
  offer: IncomingOfferEvent;
  onRespond: (accept: boolean, skippedIndices?: number[]) => void;
}) {
  const [selectedIndices, setSelectedIndices] = useState<Set<number>>(
    () => new Set(offer.files.map((_, idx) => idx)),
  );

  const toggleIndex = (idx: number) => {
    setSelectedIndices((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const selectedCount = offer.is_clipboard ? offer.files.length : selectedIndices.size;
  const selectedBytes = offer.is_clipboard
    ? offer.total_bytes
    : offer.files.reduce((sum, f, idx) => (selectedIndices.has(idx) ? sum + f.size : sum), 0);

  const handleAccept = () => {
    if (offer.is_clipboard) {
      onRespond(true, []);
      return;
    }
    const skipped = offer.files
      .map((_, idx) => idx)
      .filter((idx) => !selectedIndices.has(idx));
    onRespond(true, skipped);
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm">
      <div className="glass-panel w-full max-w-lg rounded-2xl p-6 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h3 className="text-lg font-semibold text-white">
              {offer.is_clipboard ? "Nhận Clipboard mới" : "Nhận tệp tin mới"}
            </h3>
            <p className="mt-1 text-xs text-slate-400">
              Từ thiết bị <span className="font-medium text-cyan-300">{offer.peer_name}</span> •{" "}
              {selectedCount}/{offer.files.length} mục ({formatBytes(selectedBytes)})
            </p>
          </div>
          {!offer.is_clipboard && offer.files.length > 1 && (
            <div className="flex shrink-0 items-center gap-1.5 text-[11px]">
              <button
                type="button"
                onClick={() => setSelectedIndices(new Set(offer.files.map((_, idx) => idx)))}
                className="cursor-pointer rounded-md bg-slate-800 px-2 py-1 text-cyan-300 hover:bg-slate-700"
              >
                Chọn tất cả
              </button>
              <button
                type="button"
                onClick={() => setSelectedIndices(new Set())}
                className="cursor-pointer rounded-md bg-slate-800 px-2 py-1 text-slate-300 hover:bg-slate-700"
              >
                Bỏ chọn
              </button>
            </div>
          )}
        </div>

        <div className="my-4 max-h-60 space-y-1.5 overflow-y-auto rounded-xl border border-slate-800 bg-[#090D16]/80 p-3">
          {offer.files.map((f, idx) => {
            const checked = offer.is_clipboard || selectedIndices.has(idx);
            return (
              <label
                key={idx}
                className={`flex items-center justify-between gap-2 rounded-lg px-2 py-1 text-xs transition ${
                  offer.is_clipboard ? "" : "cursor-pointer hover:bg-slate-800/70"
                } ${checked ? "text-slate-200" : "text-slate-500 line-through"}`}
              >
                <span className="flex min-w-0 items-center gap-2">
                  {!offer.is_clipboard && (
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={() => toggleIndex(idx)}
                      className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[#00D4FF]"
                    />
                  )}
                  <File className="h-3.5 w-3.5 shrink-0 text-cyan-400" />
                  <span className="truncate">{f.relative_path}</span>
                </span>
                <span className="ml-2 shrink-0 text-slate-400">{formatBytes(f.size)}</span>
              </label>
            );
          })}
        </div>

        <div className="flex gap-2.5">
          <button
            type="button"
            onClick={() => onRespond(false)}
            className="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-xl bg-slate-800 py-2.5 text-sm font-medium text-slate-200 hover:bg-rose-500/20 hover:text-rose-300"
          >
            <X className="h-4 w-4" />
            Từ chối
          </button>
          <button
            type="button"
            disabled={!offer.is_clipboard && selectedCount === 0}
            onClick={handleAccept}
            className="inline-flex flex-1 cursor-pointer items-center justify-center gap-1.5 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] py-2.5 text-sm font-semibold text-slate-950 disabled:cursor-not-allowed disabled:opacity-40"
          >
            <Check className="h-4 w-4" />
            Chấp nhận{!offer.is_clipboard && offer.files.length > 1 ? ` (${selectedCount})` : ""}
          </button>
        </div>
      </div>
    </div>
  );
}

export function AppUpdateModal({
  update,
  busy,
  onConfirm,
  onDismiss,
}: {
  update: AppUpdateReadyEvent;
  busy: boolean;
  onConfirm: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-sm">
      <div className="glass-panel w-full max-w-md rounded-2xl p-6 shadow-2xl">
        <div className="mb-3 flex items-center gap-3">
          <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-400">
            <DownloadCloud className="h-6 w-6" />
          </div>
          <div>
            <h3 className="text-base font-semibold text-white">
              Bản cập nhật LjruiDrop v{update.version} đã sẵn sàng
            </h3>
            <p className="text-xs text-slate-400">
              Nhận từ <span className="font-medium text-cyan-300">{update.peer_name}</span> qua PSK
              + E2EE
            </p>
          </div>
        </div>

        <div className="my-4 rounded-xl border border-emerald-500/25 bg-[#090D16]/85 p-3 text-xs">
          <p className="flex items-center gap-1.5 font-medium text-emerald-300">
            <ShieldCheck className="h-4 w-4" />
            Đã xác thực toàn vẹn SHA-256 tuyệt đối
          </p>
          <code className="mt-1.5 block truncate font-mono text-[10px] text-slate-400">
            {update.sha256}
          </code>
        </div>

        <div className="flex gap-2.5">
          <button
            type="button"
            disabled={busy}
            onClick={onDismiss}
            className="flex-1 cursor-pointer rounded-xl bg-slate-800 py-2.5 text-sm font-medium text-slate-300 hover:bg-slate-700 disabled:opacity-50"
          >
            Để sau
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={onConfirm}
            className="flex-1 cursor-pointer rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-2.5 text-sm font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-50"
          >
            {busy ? "Đang cập nhật..." : `Cập nhật lên v${update.version} & Khởi động lại ngay`}
          </button>
        </div>
      </div>
    </div>
  );
}
