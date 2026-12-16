import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Check,
  CloudDownload,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  FolderOpen,
  FolderSync,
  Gauge,
  Github,
  KeyRound,
  Keyboard,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import {
  formatBytes,
  formatTimestamp,
  type AppSettings,
  type GithubUpdateInfo,
  type GithubUpdateProgress,
  type PeerInfo,
  type TrustedPeer,
} from "../types";

interface Props {
  settings: AppSettings;
  appVersion: string;
  networkFingerprint: string;
  firewallReady: boolean | null;
  firewallBusy: boolean;
  selectedPeers: PeerInfo[];
  trustedPeers: TrustedPeer[];
  pushingUpdate: boolean;
  githubUpdate: GithubUpdateInfo | null;
  checkingGithubUpdate: boolean;
  downloadingGithubUpdate: boolean;
  applyingUpdate: boolean;
  githubDownloadProgress: GithubUpdateProgress | null;
  onCheckGithubUpdate: () => Promise<void>;
  onDownloadGithubUpdate: () => Promise<void>;
  onPushSelfUpdate: () => Promise<void>;
  onEnsureFirewall: () => Promise<void>;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onRemoveTrustedPeer: (deviceId: string) => Promise<void>;
  onOpenDownloadFolder: (path?: string) => void;
  onOpenExternalUrl: (url: string) => void;
}

const BANDWIDTH_PRESETS = [
  { label: "Không giới hạn", value: 0 },
  { label: "10 MB/s", value: 10 },
  { label: "25 MB/s", value: 25 },
  { label: "50 MB/s", value: 50 },
  { label: "100 MB/s", value: 100 },
];

type BoolSettingKey =
  | "auto_accept"
  | "auto_start"
  | "context_menu_enabled"
  | "live_clipboard_sync"
  | "sound_notifications"
  | "desktop_notifications"
  | "organize_by_date"
  | "hot_drop_enabled"
  | "strict_tofu";

export function SettingsView({
  settings,
  appVersion,
  networkFingerprint,
  firewallReady,
  firewallBusy,
  selectedPeers,
  trustedPeers,
  pushingUpdate,
  githubUpdate,
  checkingGithubUpdate,
  downloadingGithubUpdate,
  applyingUpdate,
  githubDownloadProgress,
  onCheckGithubUpdate,
  onDownloadGithubUpdate,
  onPushSelfUpdate,
  onEnsureFirewall,
  onUpdateSettings,
  onRemoveTrustedPeer,
  onOpenDownloadFolder,
  onOpenExternalUrl,
}: Props) {
  const [copied, setCopied] = useState(false);
  const [saving, setSaving] = useState(false);
  const [passphraseInput, setPassphraseInput] = useState(settings.room_passphrase ?? "");
  const [showPassphrase, setShowPassphrase] = useState(false);
  const onlineSelectedPeers = selectedPeers.filter((p) => p.online);

  async function toggle(key: BoolSettingKey) {
    setSaving(true);
    try {
      await onUpdateSettings({ ...settings, [key]: !settings[key] });
    } finally {
      setSaving(false);
    }
  }

  async function setBandwidth(mbps: number) {
    setSaving(true);
    try {
      await onUpdateSettings({ ...settings, max_bandwidth_mbps: mbps });
    } finally {
      setSaving(false);
    }
  }

  async function pickFolder(field: "download_dir" | "hot_drop_dir", title: string) {
    const selected = await open({
      directory: true,
      multiple: false,
      title,
      defaultPath: settings[field],
    });
    if (selected && typeof selected === "string") {
      setSaving(true);
      try {
        await onUpdateSettings({ ...settings, [field]: selected });
      } finally {
        setSaving(false);
      }
    }
  }

  async function copyFingerprint() {
    await navigator.clipboard.writeText(networkFingerprint);
    setCopied(true);
    setTimeout(() => setCopied(false), 1800);
  }

  async function applyRoomPassphrase(nextPass: string) {
    setSaving(true);
    try {
      setPassphraseInput(nextPass);
      await onUpdateSettings({ ...settings, room_passphrase: nextPass });
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="space-y-4 overflow-y-auto pr-1 pb-4">
      {/* Download folder */}
      <div className="glass-panel rounded-2xl p-5">
        <h3 className="text-sm font-semibold text-white">Thư mục lưu tệp nhận</h3>
        <p className="mt-0.5 text-xs text-slate-400">
          Pre-allocate ổ đĩa, xác thực BLAKE3 từng chunk, Smart Bypass LZ4 cho video/ảnh/zip và tự
          dọn tệp tạm cũ hơn 7 ngày.
        </p>
        <div className="mt-3 flex flex-col gap-2 sm:flex-row">
          <div className="flex-1 truncate rounded-xl border border-slate-700/70 bg-[#060911] px-3.5 py-2.5 font-mono text-xs text-slate-200">
            {settings.download_dir}
          </div>
          <button
            disabled={saving}
            onClick={() => pickFolder("download_dir", "Chọn thư mục lưu tệp mặc định")}
            className="cursor-pointer rounded-xl bg-cyan-500/15 px-4 py-2 text-xs font-semibold text-cyan-300 transition hover:bg-cyan-500/25"
          >
            Thay đổi
          </button>
          <button
            onClick={() => onOpenDownloadFolder()}
            className="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-xl bg-slate-800 px-4 py-2 text-xs font-medium text-slate-200 transition hover:bg-slate-700"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            Mở
          </button>
        </div>
      </div>

      {/* Hot Drop Folder Watcher */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-start gap-2.5">
            <FolderSync className="mt-0.5 h-4 w-4 shrink-0 text-[#00D4FF]" />
            <div>
              <h3 className="text-sm font-semibold text-white">
                Thư mục gửi tự động (Hot Drop Folder)
              </h3>
              <p className="mt-0.5 text-xs text-slate-400">
                Bất kỳ tệp mới nào được lưu hoặc kéo vào thư mục này sẽ tự động gửi sang máy đích
                đang trực tuyến ngay khi ghi xong.
              </p>
            </div>
          </div>
          <SwitchButton
            checked={settings.hot_drop_enabled}
            disabled={saving}
            onChange={() => toggle("hot_drop_enabled")}
          />
        </div>
        <div className="mt-3 flex flex-col gap-2 sm:flex-row">
          <div className="flex-1 truncate rounded-xl border border-slate-700/70 bg-[#060911] px-3.5 py-2.5 font-mono text-xs text-slate-200">
            {settings.hot_drop_dir}
          </div>
          <button
            disabled={saving}
            onClick={() => pickFolder("hot_drop_dir", "Chọn thư mục Hot Drop theo dõi tự động")}
            className="cursor-pointer rounded-xl bg-cyan-500/15 px-4 py-2 text-xs font-semibold text-cyan-300 transition hover:bg-cyan-500/25"
          >
            Chọn thư mục
          </button>
          <button
            onClick={() => onOpenDownloadFolder(settings.hot_drop_dir)}
            className="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-xl bg-slate-800 px-4 py-2 text-xs font-medium text-slate-200 transition hover:bg-slate-700"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            Mở
          </button>
        </div>
      </div>

      {/* Productivity & Experience Toggles */}
      <div className="glass-panel divide-y divide-slate-800/80 rounded-2xl">
        <ToggleRow
          title="Đồng bộ Clipboard tự động 2 chiều (Live Clipboard Sync)"
          description="Tự đồng bộ chữ & ảnh chụp màn hình (≤ 8 MB) giữa các máy tin cậy, lưu bộ đệm 20 mục trên RAM và chống lặp bằng BLAKE3."
          checked={settings.live_clipboard_sync}
          disabled={saving}
          onChange={() => toggle("live_clipboard_sync")}
        />
        <ToggleRow
          title="Thông báo Windows Native Toast"
          description="Hiện thông báo hệ thống khi app ẩn dưới Tray và vừa nhận xong tệp, ghi chú hoặc Clipboard."
          checked={settings.desktop_notifications}
          disabled={saving}
          onChange={() => toggle("desktop_notifications")}
        />
        <ToggleRow
          title="Âm thanh thông báo nhẹ"
          description="Phát tiếng chuông Web Audio dịu nhẹ khi nhận dữ liệu mới."
          checked={settings.sound_notifications}
          disabled={saving}
          onChange={() => toggle("sound_notifications")}
        />
        <ToggleRow
          title="Tự động phân loại tệp nhận theo ngày (YYYY-MM-DD)"
          description="Lưu tệp nhận vào thư mục con theo ngày hiện tại bên trong thư mục tải về."
          checked={settings.organize_by_date}
          disabled={saving}
          onChange={() => toggle("organize_by_date")}
        />
        <ToggleRow
          title="Tự động nhận tệp (Auto-Accept)"
          description="Tự động chấp nhận tệp & clipboard từ các thiết bị cùng khóa mạng PSK (không cần nhập PIN)."
          checked={settings.auto_accept}
          disabled={saving}
          onChange={() => toggle("auto_accept")}
        />
        <ToggleRow
          title="Tự khởi động cùng Windows"
          description="Chạy ẩn dưới System Tray ngay khi bật máy (HKCU Run, không cần Admin)."
          checked={settings.auto_start}
          disabled={saving}
          onChange={() => toggle("auto_start")}
        />
        <ToggleRow
          title='Menu chuột phải Windows Explorer ("Gửi qua LjruiDrop")'
          description="Nhấp chuột phải bất kỳ tệp/thư mục nào trong Explorer để gửi nhanh."
          checked={settings.context_menu_enabled}
          disabled={saving}
          onChange={() => toggle("context_menu_enabled")}
        />
      </div>

      {/* Bandwidth Cap */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center gap-2">
          <Gauge className="h-4 w-4 text-[#00D4FF]" />
          <h3 className="text-sm font-semibold text-white">Giới hạn băng thông truyền (MB/s)</h3>
        </div>
        <p className="mt-0.5 text-xs text-slate-400">
          Hữu ích khi gửi tệp hàng chục GB mà vẫn muốn lướt web / chơi game mượt trên cùng mạng LAN.
        </p>
        <div className="mt-3 flex flex-wrap gap-2">
          {BANDWIDTH_PRESETS.map((preset) => {
            const active = settings.max_bandwidth_mbps === preset.value;
            return (
              <button
                key={preset.value}
                type="button"
                disabled={saving}
                onClick={() => setBandwidth(preset.value)}
                className={`cursor-pointer rounded-xl px-3.5 py-2 text-xs font-medium transition ${
                  active
                    ? "bg-gradient-to-r from-[#00D4FF] to-[#2563EB] font-semibold text-slate-950"
                    : "border border-slate-700/80 bg-[#060911] text-slate-300 hover:border-cyan-400/50"
                }`}
              >
                {preset.label}
              </button>
            );
          })}
        </div>
      </div>

      {/* GitHub Releases Auto-Update */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <CloudDownload className="h-4 w-4 text-[#00D4FF]" />
              <h3 className="text-sm font-semibold text-white">
                Cập nhật tự động từ GitHub Releases
              </h3>
              <span className="rounded-full bg-cyan-500/15 px-2 py-0.5 font-mono text-[11px] font-semibold text-cyan-300">
                v{appVersion}
              </span>
            </div>
            <p className="mt-0.5 text-xs text-slate-400">
              Kiểm tra bản phát hành mới từ{" "}
              <span className="font-mono text-slate-300">minhkhang-ly/ljrui-drop</span>, tải trực
              tiếp, đối chiếu SHA-256 và tự thay thế 1 chạm.
            </p>
          </div>
          <button
            type="button"
            disabled={checkingGithubUpdate || downloadingGithubUpdate || applyingUpdate}
            onClick={onCheckGithubUpdate}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-cyan-500/35 bg-cyan-500/12 px-4 py-2 text-xs font-semibold text-cyan-200 transition hover:bg-cyan-500/22 disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${checkingGithubUpdate ? "animate-spin" : ""}`} />
            {checkingGithubUpdate ? "Đang kiểm tra..." : "Kiểm tra bản mới"}
          </button>
        </div>

        {githubUpdate && (
          <div className="mt-3 rounded-xl border border-slate-800 bg-[#060911]/90 p-3.5 text-xs">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <p className="font-semibold text-white">
                  {githubUpdate.has_update
                    ? `Có bản cập nhật mới: v${githubUpdate.latest_version}`
                    : `Bạn đang dùng phiên bản mới nhất (v${githubUpdate.current_version})`}
                </p>
                {githubUpdate.asset_name && githubUpdate.asset_size && (
                  <p className="mt-0.5 text-[11px] text-slate-400">
                    Tệp: {githubUpdate.asset_name} ({formatBytes(githubUpdate.asset_size)})
                    {githubUpdate.expected_sha256
                      ? ` • SHA-256: ${githubUpdate.expected_sha256.slice(0, 12)}…`
                      : ""}
                  </p>
                )}
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => onOpenExternalUrl(githubUpdate.release_url)}
                  className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800 px-2.5 py-1.5 text-[11px] text-slate-200 hover:bg-slate-700"
                >
                  <ExternalLink className="h-3 w-3" />
                  Xem Release
                </button>
                {githubUpdate.has_update && githubUpdate.download_url && (
                  <button
                    type="button"
                    disabled={downloadingGithubUpdate || applyingUpdate}
                    onClick={onDownloadGithubUpdate}
                    className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-1.5 text-[11px] font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-50"
                  >
                    <CloudDownload className="h-3.5 w-3.5" />
                    {applyingUpdate
                      ? "Đang cài đặt & khởi động lại..."
                      : downloadingGithubUpdate
                        ? "Đang tải & xác thực..."
                        : `Tải & Cập nhật v${githubUpdate.latest_version}`}
                  </button>
                )}
              </div>
            </div>

            {(downloadingGithubUpdate || applyingUpdate) && githubDownloadProgress && (
              <div className="mt-2.5">
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
                  <div
                    className="h-full rounded-full bg-gradient-to-r from-[#00D4FF] to-[#2563EB] transition-all"
                    style={{
                      width: `${applyingUpdate ? 100 : Math.min(100, githubDownloadProgress.percent)}%`,
                    }}
                  />
                </div>
                <p className="mt-1 font-mono text-[10px] text-cyan-300 tabular-nums">
                  {applyingUpdate
                    ? "100% • Đã xác thực SHA-256 — đang cài đặt & khởi động lại..."
                    : `${formatBytes(githubDownloadProgress.downloaded)}${
                        githubDownloadProgress.total > 0
                          ? ` / ${formatBytes(githubDownloadProgress.total)} (${githubDownloadProgress.percent.toFixed(0)}%)`
                          : ""
                      }`}
                </p>
              </div>
            )}

            {githubUpdate.release_notes && (
              <p className="mt-2 line-clamp-4 whitespace-pre-line text-[11px] text-slate-400">
                {githubUpdate.release_notes}
              </p>
            )}
          </div>
        )}
      </div>

      {/* LAN Self-Update */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <RefreshCw className="h-4 w-4 text-emerald-400" />
              <h3 className="text-sm font-semibold text-white">
                Cập nhật ngang hàng (LAN Self-Update)
              </h3>
            </div>
            <p className="mt-0.5 text-xs text-slate-400">
              Đẩy trực tiếp tệp portable hiện tại sang máy kia trong mạng LAN qua PSK + E2EE + xác
              thực SHA-256.
            </p>
          </div>
          <button
            type="button"
            disabled={onlineSelectedPeers.length === 0 || pushingUpdate}
            onClick={onPushSelfUpdate}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-4 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${pushingUpdate ? "animate-spin" : ""}`} />
            {pushingUpdate
              ? "Đang đẩy cập nhật..."
              : onlineSelectedPeers.length === 1
                ? `Đẩy sang ${onlineSelectedPeers[0].device_name}`
                : onlineSelectedPeers.length > 1
                  ? `Đẩy sang ${onlineSelectedPeers.length} máy`
                  : "Đẩy sang máy đang chọn"}
          </button>
        </div>
      </div>

      {/* Global Hotkeys */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center gap-2">
          <Keyboard className="h-4 w-4 text-[#00D4FF]" />
          <h3 className="text-sm font-semibold text-white">Phím tắt toàn cục (Global Hotkeys)</h3>
        </div>
        <div className="mt-3 grid grid-cols-1 gap-2.5 text-xs sm:grid-cols-3">
          <div className="flex items-center justify-between rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5">
            <span className="text-slate-300">Gửi nhanh Clipboard</span>
            <kbd className="rounded-md border border-slate-700 bg-slate-800 px-2 py-0.5 font-mono text-[11px] font-semibold text-cyan-300">
              Ctrl + Shift + D
            </kbd>
          </div>
          <div className="flex items-center justify-between rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5">
            <span className="text-slate-300">Chụp màn hình &amp; gửi</span>
            <kbd className="rounded-md border border-slate-700 bg-slate-800 px-2 py-0.5 font-mono text-[11px] font-semibold text-cyan-300">
              Ctrl + Shift + S
            </kbd>
          </div>
          <div className="flex items-center justify-between rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5">
            <span className="text-slate-300">Hiện / Ẩn LjruiDrop</span>
            <kbd className="rounded-md border border-slate-700 bg-slate-800 px-2 py-0.5 font-mono text-[11px] font-semibold text-cyan-300">
              Ctrl + Shift + L
            </kbd>
          </div>
        </div>
      </div>

      {/* Windows Firewall Status (Public & Private) */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-start gap-2.5">
            {firewallReady ? (
              <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-400" />
            ) : (
              <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
            )}
            <div>
              <h3 className="text-sm font-semibold text-white">
                Windows Firewall (Public &amp; Private)
              </h3>
              <p className="mt-0.5 text-xs text-slate-400">
                Mở cổng nội bộ UDP 47821, TCP 47822 &amp; TCP 47823 (Web Drop) cho cả mạng Public và
                Private.
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2">
            {firewallReady === true ? (
              <span className="rounded-full bg-emerald-500/15 px-3 py-1 text-xs font-medium text-emerald-300">
                Đã mở
              </span>
            ) : (
              <>
                <span className="rounded-full bg-amber-500/15 px-3 py-1 text-xs font-medium text-amber-300">
                  {firewallReady === null ? "Đang kiểm tra..." : "Chưa mở"}
                </span>
                <button
                  type="button"
                  disabled={firewallBusy}
                  onClick={onEnsureFirewall}
                  className="cursor-pointer rounded-xl bg-amber-400 px-3.5 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-amber-300 disabled:cursor-not-allowed disabled:opacity-50"
                >
                  {firewallBusy ? "Đang xin UAC..." : "Mở Firewall ngay"}
                </button>
              </>
            )}
          </div>
        </div>
      </div>

      {/* Portable Private Network & Cryptography */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-emerald-400" />
            <h3 className="text-sm font-semibold text-white">
              Mạng riêng Portable (Zero-Setup E2EE)
            </h3>
          </div>
          <span className="rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-[11px] font-medium text-emerald-300">
            Rekey mỗi 1 GB
          </span>
        </div>

        <p className="mt-1.5 text-xs text-slate-400">
          Khóa phiên AES-256-GCM tự động xoay khóa (ratchet) mỗi 1 GiB dữ liệu truyền. Thiết bị lạ
          chung Wi-Fi/LAN bị chặn âm thầm ngay từ gói UDP và bước bắt tay TCP (hiển thị ở Khiên bảo
          mật).
        </p>

        <div className="mt-3 grid grid-cols-1 gap-3 text-xs sm:grid-cols-2">
          <div className="rounded-xl bg-[#060911]/85 p-3">
            <p className="text-slate-500">Chuẩn mã hóa đầu cuối</p>
            <p className="mt-0.5 font-medium text-emerald-300">
              PSK-256 + X25519 + AES-256-GCM (1GB Rekey)
            </p>
          </div>
          <div className="rounded-xl bg-[#060911]/85 p-3">
            <p className="text-slate-500">Toàn vẹn &amp; Hiệu năng</p>
            <p className="mt-0.5 font-medium text-slate-100">
              BLAKE3 + SHA-256 + Smart Bypass LZ4
            </p>
          </div>
        </div>

        <div className="mt-3 flex items-center justify-between rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5">
          <div>
            <p className="text-[11px] text-slate-500">
              PSK Network Fingerprint (rút gọn BLAKE3 — không chứa khóa gốc)
            </p>
            <code className="font-mono text-sm font-semibold tracking-wider text-cyan-300">
              {networkFingerprint}
            </code>
          </div>
          <button
            onClick={copyFingerprint}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-cyan-500/15 px-3 py-1.5 text-xs font-medium text-cyan-300 hover:bg-cyan-500/25"
          >
            {copied ? <Check className="h-3.5 w-3.5" /> : <Copy className="h-3.5 w-3.5" />}
            {copied ? "Đã copy" : "Copy"}
          </button>
        </div>

        {/* Room Passphrase (Hot PSK isolation) */}
        <div className="mt-4 rounded-xl border border-slate-800 bg-[#060911]/70 p-3.5">
          <div className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 text-[#00D4FF]" />
            <h4 className="text-xs font-semibold text-white">
              Mật khẩu phòng mạng (Room Passphrase)
            </h4>
          </div>
          <p className="mt-0.5 text-[11px] text-slate-400">
            Dẫn xuất khóa PSK 256-bit riêng qua BLAKE3, áp dụng nóng ngay lập tức để cô lập nhóm máy
            trong công ty / Wi-Fi công cộng. Để trống để dùng phòng mặc định.
          </p>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void applyRoomPassphrase(passphraseInput);
            }}
            className="mt-2.5 flex flex-wrap items-center gap-2"
          >
            <div className="relative min-w-[200px] flex-1">
              <input
                type={showPassphrase ? "text" : "password"}
                value={passphraseInput}
                onChange={(e) => setPassphraseInput(e.target.value)}
                placeholder="Để trống = phòng mặc định..."
                className="w-full rounded-lg border border-slate-700/80 bg-[#060911] py-2 pr-9 pl-3 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
              />
              <button
                type="button"
                onClick={() => setShowPassphrase((v) => !v)}
                className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer text-slate-400 hover:text-white"
              >
                {showPassphrase ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
              </button>
            </div>
            <button
              type="submit"
              disabled={saving || passphraseInput === settings.room_passphrase}
              className="cursor-pointer rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3.5 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
            >
              Áp dụng nóng
            </button>
            {settings.room_passphrase && (
              <button
                type="button"
                disabled={saving}
                onClick={() => void applyRoomPassphrase("")}
                className="cursor-pointer rounded-lg bg-slate-800 px-3 py-2 text-xs font-medium text-slate-300 hover:bg-slate-700"
              >
                Về mặc định
              </button>
            )}
          </form>
        </div>

        {/* Strict TOFU Mode & Pinned Ed25519 Keys */}
        <div className="mt-4 rounded-xl border border-slate-800 bg-[#060911]/70 p-3.5">
          <div className="flex items-center justify-between gap-4">
            <div>
              <h4 className="text-xs font-semibold text-white">
                Chế độ Strict TOFU (Chỉ tự nhận từ Thiết bị đã ghim khóa Ed25519)
              </h4>
              <p className="mt-0.5 text-[11px] text-slate-400">
                Khi bật, chỉ những máy có trong danh sách tin cậy bên dưới mới được tự động nhận tệp;
                máy lạ cần ghim khóa 1 chạm hoặc ghép đôi PIN 6 số.
              </p>
            </div>
            <SwitchButton
              checked={settings.strict_tofu}
              disabled={saving}
              onChange={() => toggle("strict_tofu")}
            />
          </div>

          <div className="mt-3 border-t border-slate-800/80 pt-3">
            <p className="mb-2 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
              Thiết bị tin cậy đã ghim khóa Ed25519 ({trustedPeers.length})
            </p>
            {trustedPeers.length === 0 ? (
              <p className="text-[11px] text-slate-500">
                Chưa ghim thiết bị nào. Bạn có thể bấm "Ghim" hoặc "Ghép đôi" trên thẻ thiết bị ở
                Sidebar.
              </p>
            ) : (
              <div className="space-y-1.5">
                {trustedPeers.map((tp) => (
                  <div
                    key={tp.device_id}
                    className="flex items-center justify-between gap-2 rounded-lg border border-slate-800/90 bg-[#060911] px-3 py-2 text-xs"
                  >
                    <div className="min-w-0">
                      <p className="truncate font-semibold text-white">
                        {tp.device_name}{" "}
                        <span className="font-mono text-[10px] text-cyan-300">
                          ({tp.device_id})
                        </span>
                      </p>
                      <p className="truncate font-mono text-[10px] text-slate-500">
                        Ed25519: {tp.identity_pubkey_hex.slice(0, 24)}… • Ghim lúc{" "}
                        {formatTimestamp(tp.paired_at)}
                      </p>
                    </div>
                    <button
                      type="button"
                      onClick={() => void onRemoveTrustedPeer(tp.device_id)}
                      className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg bg-rose-500/12 px-2.5 py-1 text-[11px] font-medium text-rose-300 hover:bg-rose-500/22"
                    >
                      <Trash2 className="h-3 w-3" />
                      Xóa khóa
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Author Copyright & About */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3">
            <img
              src="/logo-ljruidrop.png"
              alt="LjruiDrop"
              className="h-11 w-11 rounded-xl border border-cyan-400/30 object-cover"
            />
            <div>
              <h3 className="text-sm font-semibold text-white">
                LjruiDrop v{appVersion} — Tác giả: Ly Minh Khang
              </h3>
              <p className="mt-0.5 text-xs text-slate-400">
                Công cụ truyền tệp, clipboard và ghi chú nội bộ LAN tốc độ cao, mã hóa đầu cuối
                E2EE bằng Rust + Tauri v2.
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={() => onOpenExternalUrl("https://github.com/minhkhang-ly/ljrui-drop")}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-slate-700 bg-[#060911] px-3.5 py-2 text-xs font-medium text-slate-200 transition hover:border-cyan-400/50 hover:text-cyan-200"
          >
            <Github className="h-3.5 w-3.5" />
            minhkhang-ly/ljrui-drop
          </button>
        </div>
        <p className="mt-3 border-t border-slate-800/80 pt-2.5 text-[11px] text-slate-500">
          Copyright © 2026 Ly Minh Khang. Phát hành theo giấy phép MIT License.
        </p>
      </div>
    </div>
  );
}

function SwitchButton({
  checked,
  disabled,
  onChange,
}: {
  checked: boolean;
  disabled: boolean;
  onChange: () => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={onChange}
      className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer rounded-full transition-colors ${
        checked ? "bg-gradient-to-r from-[#00D4FF] to-[#2563EB]" : "bg-slate-700"
      }`}
    >
      <span
        className={`mt-0.5 inline-block h-5 w-5 rounded-full bg-white shadow transition-transform ${
          checked ? "translate-x-5" : "translate-x-0.5"
        }`}
      />
    </button>
  );
}

function ToggleRow({
  title,
  description,
  checked,
  disabled,
  onChange,
}: {
  title: string;
  description: string;
  checked: boolean;
  disabled: boolean;
  onChange: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-4 p-5">
      <div>
        <p className="text-sm font-medium text-white">{title}</p>
        <p className="mt-0.5 text-xs text-slate-400">{description}</p>
      </div>
      <SwitchButton checked={checked} disabled={disabled} onChange={onChange} />
    </div>
  );
}
