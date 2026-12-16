import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ArrowRight,
  Calendar,
  FolderOpen,
  Inbox,
  MousePointerClick,
  Power,
  ShieldCheck,
} from "lucide-react";
import type { AppSettings } from "../types";

interface Props {
  settings: AppSettings;
  appVersion: string;
  onComplete: (next: AppSettings) => Promise<void>;
}

type WizardToggleKey =
  | "organize_by_date"
  | "auto_start"
  | "context_menu_enabled"
  | "auto_accept";

export function OnboardingWizard({ settings, appVersion, onComplete }: Props) {
  const [draft, setDraft] = useState<AppSettings>(() => ({ ...settings }));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function pickDownloadDir() {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Chọn thư mục lưu tệp nhận về",
      defaultPath: draft.download_dir,
    });
    if (selected && typeof selected === "string") {
      setError(null);
      setDraft((prev) => ({ ...prev, download_dir: selected }));
    }
  }

  function toggle(key: WizardToggleKey) {
    setDraft((prev) => ({ ...prev, [key]: !prev[key] }));
  }

  async function handleFinish() {
    if (saving) return;
    setSaving(true);
    setError(null);
    try {
      await onComplete({ ...draft, onboarding_completed: true });
    } catch (err) {
      setError(String(err));
      setSaving(false);
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-[#04070E]/85 p-4 backdrop-blur-md">
      <div className="glass-panel w-full max-w-lg rounded-2xl p-6 shadow-2xl">
        {/* Header */}
        <div className="flex items-center gap-3.5">
          <img
            src="/logo-ljruidrop.png"
            alt="LjruiDrop"
            className="h-12 w-12 rounded-2xl object-cover ring-1 ring-cyan-400/40"
          />
          <div>
            <div className="flex items-center gap-2">
              <h2 className="text-lg font-bold tracking-tight text-white">
                Chào mừng đến với LjruiDrop
              </h2>
              <span className="rounded bg-cyan-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-cyan-300">
                v{appVersion}
              </span>
            </div>
            <p className="mt-0.5 flex items-center gap-1.5 text-xs text-slate-400">
              <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
              Thiết lập nhanh thư mục lưu tệp & tích hợp hệ thống trước khi bắt đầu.
            </p>
          </div>
        </div>

        {/* Download directory picker */}
        <div className="mt-5 rounded-xl border border-slate-800 bg-[#060911]/90 p-3.5">
          <label className="block text-xs font-semibold text-slate-200">
            Thư mục lưu tệp nhận về
          </label>
          <p className="mt-0.5 text-[11px] text-slate-400">
            Mọi tệp gửi qua mạng LAN hoặc Web Drop QR sẽ được lưu tại đây.
          </p>
          <div className="mt-2.5 flex flex-col gap-2 sm:flex-row">
            <div
              title={draft.download_dir}
              className="flex-1 truncate rounded-xl border border-slate-700/70 bg-[#0B101D] px-3 py-2 font-mono text-xs text-slate-200"
            >
              {draft.download_dir}
            </div>
            <button
              type="button"
              disabled={saving}
              onClick={pickDownloadDir}
              className="inline-flex shrink-0 cursor-pointer items-center justify-center gap-1.5 rounded-xl border border-cyan-500/35 bg-cyan-500/15 px-3.5 py-2 text-xs font-semibold text-cyan-200 transition hover:bg-cyan-500/25 disabled:opacity-50"
            >
              <FolderOpen className="h-3.5 w-3.5" />
              Chọn thư mục...
            </button>
          </div>
        </div>

        {/* Quick toggles */}
        <div className="mt-3.5 divide-y divide-slate-800/80 rounded-xl border border-slate-800 bg-[#060911]/75 px-3.5">
          <WizardToggleRow
            icon={<Calendar className="h-4 w-4 text-cyan-300" />}
            label="Phân loại tệp nhận theo ngày"
            hint="Tự động tạo thư mục con YYYY-MM-DD trong thư mục lưu."
            checked={draft.organize_by_date}
            disabled={saving}
            onChange={() => toggle("organize_by_date")}
          />
          <WizardToggleRow
            icon={<Power className="h-4 w-4 text-cyan-300" />}
            label="Tự khởi động cùng Windows"
            hint="Chạy nền ở System Tray ngay khi đăng nhập máy."
            checked={draft.auto_start}
            disabled={saving}
            onChange={() => toggle("auto_start")}
          />
          <WizardToggleRow
            icon={<MousePointerClick className="h-4 w-4 text-cyan-300" />}
            label="Menu chuột phải Windows Explorer"
            hint="Thêm mục 'Gửi nhanh qua LjruiDrop' khi chuột phải vào tệp."
            checked={draft.context_menu_enabled}
            disabled={saving}
            onChange={() => toggle("context_menu_enabled")}
          />
          <WizardToggleRow
            icon={<Inbox className="h-4 w-4 text-cyan-300" />}
            label="Tự động lưu tệp từ thiết bị chung mạng"
            hint="Nhận thẳng từ thiết bị đã ghép đôi hoặc cùng mạng PSK."
            checked={draft.auto_accept}
            disabled={saving}
            onChange={() => toggle("auto_accept")}
          />
        </div>

        {error && (
          <p className="mt-3 rounded-lg border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-xs text-rose-200">
            {error}
          </p>
        )}

        <button
          type="button"
          disabled={saving}
          onClick={handleFinish}
          className="mt-5 inline-flex w-full cursor-pointer items-center justify-center gap-2 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] py-3 text-sm font-bold text-slate-950 shadow-lg shadow-cyan-500/15 transition hover:brightness-110 disabled:opacity-50"
        >
          {saving ? "Đang lưu cấu hình..." : "Hoàn tất & Bắt đầu sử dụng"}
          {!saving && <ArrowRight className="h-4 w-4" />}
        </button>
      </div>
    </div>
  );
}

function WizardToggleRow({
  icon,
  label,
  hint,
  checked,
  disabled,
  onChange,
}: {
  icon: React.ReactNode;
  label: string;
  hint: string;
  checked: boolean;
  disabled: boolean;
  onChange: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-3 py-2.5">
      <div className="flex items-start gap-2.5">
        <div className="mt-0.5 shrink-0">{icon}</div>
        <div>
          <p className="text-xs font-semibold text-white">{label}</p>
          <p className="text-[11px] text-slate-400">{hint}</p>
        </div>
      </div>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        disabled={disabled}
        onClick={onChange}
        className={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition disabled:opacity-50 ${
          checked ? "bg-[#00D4FF]" : "bg-slate-700"
        }`}
      >
        <span
          className={`inline-block h-3.5 w-3.5 transform rounded-full bg-white transition ${
            checked ? "translate-x-4.5" : "translate-x-1"
          }`}
        />
      </button>
    </div>
  );
}
