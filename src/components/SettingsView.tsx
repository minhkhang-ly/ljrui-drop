import { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  Activity,
  BookmarkCheck,
  Check,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  FileDown,
  Filter,
  FolderOpen,
  FolderSync,
  Gauge,
  Github,
  KeyRound,
  Keyboard,
  Pin,
  Plus,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import {
  formatBytes,
  formatTimestamp,
  type AppSettings,
  type ConfigProfile,
  type DiagnosticBundleReport,
  type GithubUpdateInfo,
  type GithubUpdateProgress,
  type LanBenchmarkReport,
  type PeerInfo,
  type SmartRuleConfig,
  type SyncActivityLog,
  type SyncPairConfig,
  type TrustedPeer,
} from "../types";

interface Props {
  settings: AppSettings;
  appVersion: string;
  networkFingerprint: string;
  firewallReady: boolean | null;
  firewallBusy: boolean;
  peers: PeerInfo[];
  selectedPeers: PeerInfo[];
  trustedPeers: TrustedPeer[];
  syncActivityLogs: SyncActivityLog[];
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
  onUpdateTrustedPeerRules: (
    deviceId: string,
    alias: string | null,
    customDownloadDir: string | null,
    autoAcceptOverride: boolean | null,
    pinned: boolean,
  ) => Promise<void>;
  onTriggerFolderSync: (pairId?: string) => Promise<void>;
  onRefreshSyncLogs: () => Promise<void>;
  onRunLanBenchmark: (peerId: string, sizeMb: number) => Promise<LanBenchmarkReport>;
  onApplyConfigProfile: (profileId: string) => Promise<void>;
  onExportDiagnosticBundle: (savePath?: string) => Promise<DiagnosticBundleReport>;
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
  | "strict_tofu"
  | "focus_mode";

const DEFAULT_SYNC_IGNORES = [
  ".git",
  "node_modules",
  "target",
  ".DS_Store",
  "Thumbs.db",
  "*.ljruidrop.part",
  "*.ljruipart",
  "*.tmp",
];

export function SettingsView({
  settings,
  appVersion,
  networkFingerprint,
  firewallReady,
  firewallBusy,
  peers,
  selectedPeers,
  trustedPeers,
  syncActivityLogs,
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
  onUpdateTrustedPeerRules,
  onTriggerFolderSync,
  onRefreshSyncLogs,
  onRunLanBenchmark,
  onApplyConfigProfile,
  onExportDiagnosticBundle,
  onOpenDownloadFolder,
  onOpenExternalUrl,
}: Props) {
  const [copied, setCopied] = useState(false);
  const [saving, setSaving] = useState(false);
  const [passphraseInput, setPassphraseInput] = useState(settings.room_passphrase ?? "");
  const [showPassphrase, setShowPassphrase] = useState(false);

  // Config Profiles state
  const [newProfileName, setNewProfileName] = useState("");

  // Smart Rules state
  const [ruleName, setRuleName] = useState("");
  const [ruleExtFilter, setRuleExtFilter] = useState("");
  const [ruleMinMb, setRuleMinMb] = useState("");
  const [ruleMaxMb, setRuleMaxMb] = useState("");
  const [ruleAction, setRuleAction] = useState<"skip" | "route_dir" | "auto_copy_text">("skip");
  const [ruleTargetDir, setRuleTargetDir] = useState("");

  // Live Folder Sync state
  const [newSyncDir, setNewSyncDir] = useState("");
  const [newSyncPeerId, setNewSyncPeerId] = useState("");
  const [newSyncIgnores, setNewSyncIgnores] = useState(DEFAULT_SYNC_IGNORES.join(", "));
  const [newSyncDeletes, setNewSyncDeletes] = useState(false);
  const [newSyncMode, setNewSyncMode] = useState<"bidirectional" | "push_only" | "pull_only">(
    "bidirectional",
  );
  const [newMinFreeGb, setNewMinFreeGb] = useState(2);
  const [syncingPairId, setSyncingPairId] = useState<string | null>(null);

  // Diagnostic Bundle state
  const [exportingDiag, setExportingDiag] = useState(false);
  const [diagSavedPath, setDiagSavedPath] = useState<string | null>(null);

  // LAN Benchmark state
  const onlinePeers = peers.filter((p) => p.online);
  const onlineSelectedPeers = selectedPeers.filter((p) => p.online);
  const [benchPeerId, setBenchPeerId] = useState<string>(
    onlineSelectedPeers[0]?.device_id ?? onlinePeers[0]?.device_id ?? "",
  );
  const [benchSizeMb, setBenchSizeMb] = useState<number>(128);
  const [benchRunning, setBenchRunning] = useState(false);
  const [benchReport, setBenchReport] = useState<LanBenchmarkReport | null>(null);
  const [benchError, setBenchError] = useState<string | null>(null);

  // Per-Peer Rules editor state
  const [editingPeerId, setEditingPeerId] = useState<string | null>(null);
  const [ruleAlias, setRuleAlias] = useState("");
  const [ruleDir, setRuleDir] = useState("");
  const [ruleAutoAccept, setRuleAutoAccept] = useState<"default" | "always" | "ask">("default");
  const [rulePinned, setRulePinned] = useState(false);

  const effectiveBenchPeerId = onlinePeers.some((p) => p.device_id === benchPeerId)
    ? benchPeerId
    : (onlineSelectedPeers[0]?.device_id ?? onlinePeers[0]?.device_id ?? "");

  function openRuleEditor(tp: TrustedPeer) {
    if (editingPeerId === tp.device_id) {
      setEditingPeerId(null);
      return;
    }
    setEditingPeerId(tp.device_id);
    setRuleAlias(tp.alias ?? "");
    setRuleDir(tp.custom_download_dir ?? "");
    setRuleAutoAccept(
      tp.auto_accept_override === true
        ? "always"
        : tp.auto_accept_override === false
          ? "ask"
          : "default",
    );
    setRulePinned(Boolean(tp.pinned));
  }

  async function saveRuleEditor(deviceId: string) {
    setSaving(true);
    try {
      await onUpdateTrustedPeerRules(
        deviceId,
        ruleAlias.trim() || null,
        ruleDir.trim() || null,
        ruleAutoAccept === "default" ? null : ruleAutoAccept === "always",
        rulePinned,
      );
      setEditingPeerId(null);
    } finally {
      setSaving(false);
    }
  }

  async function pickSyncFolder() {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Chọn thư mục đồng bộ 2 chiều (Live Folder Sync)",
    });
    if (selected && typeof selected === "string") {
      setNewSyncDir(selected);
    }
  }

  async function addSyncPair() {
    const peerId = newSyncPeerId || onlinePeers[0]?.device_id || trustedPeers[0]?.device_id;
    if (!newSyncDir.trim() || !peerId) return;
    const peerObj =
      peers.find((p) => p.device_id === peerId) ?? trustedPeers.find((t) => t.device_id === peerId);
    const pair: SyncPairConfig = {
      id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      local_dir: newSyncDir.trim(),
      peer_id: peerId,
      peer_name:
        (peerObj && "alias" in peerObj && peerObj.alias) || peerObj?.device_name || peerId,
      enabled: true,
      ignore_patterns: newSyncIgnores
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      sync_deletes: newSyncDeletes,
      sync_mode: newSyncMode,
      min_free_disk_gb: Math.max(0, Number(newMinFreeGb) || 0),
    };
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        sync_pairs: [...(settings.sync_pairs ?? []), pair],
      });
      setNewSyncDir("");
    } finally {
      setSaving(false);
    }
  }

  async function updateSyncPairMode(pairId: string, sync_mode: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        sync_pairs: (settings.sync_pairs ?? []).map((p) =>
          p.id === pairId ? { ...p, sync_mode } : p,
        ),
      });
    } finally {
      setSaving(false);
    }
  }

  async function addSmartRule() {
    const trimmedName = ruleName.trim();
    if (!trimmedName) return;
    if (ruleAction === "route_dir" && !ruleTargetDir.trim()) return;
    const minVal = ruleMinMb.trim() ? Math.max(0, Number(ruleMinMb)) : null;
    const maxVal = ruleMaxMb.trim() ? Math.max(0, Number(ruleMaxMb)) : null;
    const nextRule: SmartRuleConfig = {
      id: `rule-${Date.now().toString(36)}`,
      name: trimmedName,
      enabled: true,
      extension_filter: ruleExtFilter.trim(),
      min_size_mb: minVal !== null && !Number.isNaN(minVal) ? minVal : null,
      max_size_mb: maxVal !== null && !Number.isNaN(maxVal) ? maxVal : null,
      action: ruleAction,
      target_dir: ruleAction === "route_dir" ? ruleTargetDir.trim() : "",
    };
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        smart_rules: [...(settings.smart_rules ?? []), nextRule],
      });
      setRuleName("");
      setRuleExtFilter("");
      setRuleMinMb("");
      setRuleMaxMb("");
      setRuleTargetDir("");
    } finally {
      setSaving(false);
    }
  }

  async function toggleSmartRule(ruleId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        smart_rules: (settings.smart_rules ?? []).map((r) =>
          r.id === ruleId ? { ...r, enabled: !r.enabled } : r,
        ),
      });
    } finally {
      setSaving(false);
    }
  }

  async function removeSmartRule(ruleId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        smart_rules: (settings.smart_rules ?? []).filter((r) => r.id !== ruleId),
      });
    } finally {
      setSaving(false);
    }
  }

  async function saveCurrentAsProfile() {
    const trimmed = newProfileName.trim();
    if (!trimmed) return;
    const profile: ConfigProfile = {
      id: `prof-${Date.now().toString(36)}`,
      name: trimmed,
      room_passphrase: settings.room_passphrase,
      download_dir: settings.download_dir,
      hot_drop_dir: settings.hot_drop_dir,
      strict_tofu: settings.strict_tofu,
      focus_mode: settings.focus_mode,
    };
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        config_profiles: [...(settings.config_profiles ?? []), profile],
        active_profile_id: profile.id,
      });
      setNewProfileName("");
    } finally {
      setSaving(false);
    }
  }

  async function removeProfile(profileId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        config_profiles: (settings.config_profiles ?? []).filter((p) => p.id !== profileId),
        active_profile_id:
          settings.active_profile_id === profileId ? null : settings.active_profile_id,
      });
    } finally {
      setSaving(false);
    }
  }

  async function handleExportDiag() {
    if (exportingDiag) return;
    setExportingDiag(true);
    try {
      const target = await save({
        title: "Xuất báo cáo chẩn đoán ẩn danh LjruiDrop",
        defaultPath: `ljruidrop-diagnostic-${Math.floor(Date.now() / 1000)}.json`,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (target === null) {
        return;
      }
      const res = await onExportDiagnosticBundle(target);
      setDiagSavedPath(res.saved_path);
    } finally {
      setExportingDiag(false);
    }
  }

  async function toggleSyncPairDeletes(pairId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        sync_pairs: (settings.sync_pairs ?? []).map((p) =>
          p.id === pairId ? { ...p, sync_deletes: !p.sync_deletes } : p,
        ),
      });
    } finally {
      setSaving(false);
    }
  }

  async function toggleSyncPair(pairId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        sync_pairs: (settings.sync_pairs ?? []).map((p) =>
          p.id === pairId ? { ...p, enabled: !p.enabled } : p,
        ),
      });
    } finally {
      setSaving(false);
    }
  }

  async function removeSyncPair(pairId: string) {
    setSaving(true);
    try {
      await onUpdateSettings({
        ...settings,
        sync_pairs: (settings.sync_pairs ?? []).filter((p) => p.id !== pairId),
      });
    } finally {
      setSaving(false);
    }
  }

  async function handleRunBenchmark() {
    if (!effectiveBenchPeerId || benchRunning) return;
    setBenchRunning(true);
    setBenchError(null);
    try {
      const report = await onRunLanBenchmark(effectiveBenchPeerId, benchSizeMb);
      setBenchReport(report);
    } catch (err) {
      setBenchError(String(err));
    } finally {
      setBenchRunning(false);
    }
  }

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
      {/* Config Profiles (1-tap quick workspace profiles) */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center gap-2">
          <BookmarkCheck className="h-4 w-4 text-[#00D4FF]" />
          <h3 className="text-sm font-semibold text-white">
            Hồ sơ cấu hình nhanh (Config Profiles)
          </h3>
        </div>
        <p className="mt-0.5 text-xs text-slate-400">
          Lưu trạng thái hiện tại (Phòng mạng PSK, Thư mục lưu, Hot Drop, Strict TOFU &amp; Chế độ
          Tập trung) để chuyển đổi 1 chạm giữa Công ty / Ở nhà / Thuyết trình.
        </p>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void saveCurrentAsProfile();
          }}
          className="mt-3 flex flex-wrap gap-2"
        >
          <input
            type="text"
            value={newProfileName}
            onChange={(e) => setNewProfileName(e.target.value)}
            placeholder="Tên hồ sơ mới (vd: Văn phòng, Nhà riêng, Thuyết trình)..."
            className="min-w-[200px] flex-1 rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
          />
          <button
            type="submit"
            disabled={saving || !newProfileName.trim()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3.5 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-40"
          >
            <Plus className="h-3.5 w-3.5" />
            Lưu hồ sơ hiện tại
          </button>
        </form>

        {(settings.config_profiles ?? []).length > 0 && (
          <div className="mt-3 flex flex-wrap gap-2">
            {(settings.config_profiles ?? []).map((prof) => {
              const active = settings.active_profile_id === prof.id;
              return (
                <div
                  key={prof.id}
                  className={`inline-flex items-center gap-2 rounded-xl border px-3 py-1.5 text-xs ${
                    active
                      ? "border-[#00D4FF]/60 bg-cyan-500/15 text-cyan-200"
                      : "border-slate-800 bg-[#060911]/90 text-slate-200"
                  }`}
                >
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void onApplyConfigProfile(prof.id)}
                    className="cursor-pointer font-semibold hover:text-[#00D4FF]"
                    title={`Áp dụng hồ sơ ${prof.name}`}
                  >
                    {active ? `✓ ${prof.name}` : prof.name}
                  </button>
                  <span className="text-[10px] text-slate-400">
                    {prof.strict_tofu ? "TOFU" : "Auto"}
                    {prof.focus_mode ? " • Focus" : ""}
                  </span>
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void removeProfile(prof.id)}
                    className="cursor-pointer text-slate-500 hover:text-rose-300"
                    title="Xóa hồ sơ"
                  >
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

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

      {/* Smart Rules (Hot Drop & Incoming File Filters) */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center gap-2">
          <Filter className="h-4 w-4 text-[#00D4FF]" />
          <h3 className="text-sm font-semibold text-white">
            Bộ lọc quy tắc thông minh (Smart Rules)
          </h3>
        </div>
        <p className="mt-0.5 text-xs text-slate-400">
          Áp dụng tự động trước khi đẩy tệp từ Hot Drop hoặc khi lưu tệp nhận về: bỏ qua tệp rác,
          chuyển hướng video/tài liệu vào thư mục riêng, hoặc tự copy nội dung tệp văn bản nhỏ.
        </p>

        <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-12">
          <input
            type="text"
            value={ruleName}
            onChange={(e) => setRuleName(e.target.value)}
            placeholder="Tên quy tắc (vd: Bỏ qua .tmp)"
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none sm:col-span-3"
          />
          <input
            type="text"
            value={ruleExtFilter}
            onChange={(e) => setRuleExtFilter(e.target.value)}
            placeholder="Đuôi: .mp4,.mkv hoặc *.tmp"
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 font-mono text-[11px] text-slate-200 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none sm:col-span-3"
          />
          <input
            type="number"
            min={0}
            value={ruleMinMb}
            onChange={(e) => setRuleMinMb(e.target.value)}
            placeholder="Min MB"
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-2.5 py-2 text-xs text-slate-200 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none sm:col-span-1"
          />
          <input
            type="number"
            min={0}
            value={ruleMaxMb}
            onChange={(e) => setRuleMaxMb(e.target.value)}
            placeholder="Max MB"
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-2.5 py-2 text-xs text-slate-200 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none sm:col-span-1"
          />
          <select
            value={ruleAction}
            onChange={(e) =>
              setRuleAction(e.target.value as "skip" | "route_dir" | "auto_copy_text")
            }
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-2.5 py-2 text-xs text-slate-100 focus:border-[#00D4FF] focus:outline-none sm:col-span-2"
          >
            <option value="skip">Bỏ qua (Skip)</option>
            <option value="route_dir">Lưu vào thư mục</option>
            <option value="auto_copy_text">Tự copy text</option>
          </select>
          <button
            type="button"
            disabled={saving || !ruleName.trim() || (ruleAction === "route_dir" && !ruleTargetDir.trim())}
            onClick={() => void addSmartRule()}
            className="inline-flex cursor-pointer items-center justify-center gap-1 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-40 sm:col-span-2"
          >
            <Plus className="h-3.5 w-3.5" />
            Thêm luật
          </button>
        </div>

        {ruleAction === "route_dir" && (
          <div className="mt-2 flex gap-2">
            <input
              type="text"
              value={ruleTargetDir}
              onChange={(e) => setRuleTargetDir(e.target.value)}
              placeholder="Thư mục đích khi khớp quy tắc..."
              className="min-w-0 flex-1 rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 font-mono text-xs text-slate-200 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
            />
            <button
              type="button"
              onClick={async () => {
                const picked = await open({
                  directory: true,
                  multiple: false,
                  title: "Chọn thư mục đích cho Smart Rule",
                });
                if (picked && typeof picked === "string") setRuleTargetDir(picked);
              }}
              className="cursor-pointer rounded-xl bg-slate-800 px-3 py-2 text-xs font-medium text-slate-200 hover:bg-slate-700"
            >
              Chọn thư mục
            </button>
          </div>
        )}

        {(settings.smart_rules ?? []).length > 0 && (
          <div className="mt-3 space-y-2">
            {(settings.smart_rules ?? []).map((r) => (
              <div
                key={r.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-white">{r.name}</span>
                    <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300">
                      {r.extension_filter || "*.*"}
                    </span>
                    {(r.min_size_mb !== null || r.max_size_mb !== null) && (
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                        {r.min_size_mb ?? 0}–{r.max_size_mb ?? "∞"} MB
                      </span>
                    )}
                    <span className="rounded bg-cyan-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-cyan-200">
                      {r.action === "skip"
                        ? "Bỏ qua"
                        : r.action === "route_dir"
                          ? `Chuyển tới: ${r.target_dir}`
                          : "Tự copy text"}
                    </span>
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  <SwitchButton
                    checked={r.enabled}
                    disabled={saving}
                    onChange={() => void toggleSmartRule(r.id)}
                  />
                  <button
                    type="button"
                    onClick={() => void removeSmartRule(r.id)}
                    className="cursor-pointer rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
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
          title="Chế độ Tập trung (Quiet / Focus Mode)"
          description="Tắt âm thanh và không bật popup nổi khi đang thuyết trình (thiết bị đã ghim & bật tự động nhận vẫn nhận âm thầm)."
          checked={settings.focus_mode}
          disabled={saving}
          onChange={() => toggle("focus_mode")}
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

      {/* 2-Way Live Folder Sync */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex items-center gap-2">
          <FolderSync className="h-4 w-4 text-[#00D4FF]" />
          <h3 className="text-sm font-semibold text-white">
            Đồng bộ thư mục 2 chiều (Live Folder Sync)
          </h3>
        </div>
        <p className="mt-0.5 text-xs text-slate-400">
          Ghép cặp thư mục giữa 2 máy tin cậy: tự đối chiếu BLAKE3 mỗi 3 giây, bỏ qua tệp tạm/git và
          chống lặp vòng (echo suppression). Hãy tạo cặp cùng ID hoặc chọn cùng thư mục ở cả 2 máy.
        </p>

        <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-12">
          <div className="flex gap-1.5 sm:col-span-5">
            <input
              type="text"
              value={newSyncDir}
              onChange={(e) => setNewSyncDir(e.target.value)}
              placeholder="Đường dẫn thư mục cục bộ..."
              className="min-w-0 flex-1 rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 font-mono text-xs text-slate-100 placeholder:text-slate-500 focus:border-[#00D4FF] focus:outline-none"
            />
            <button
              type="button"
              onClick={() => void pickSyncFolder()}
              className="cursor-pointer rounded-xl bg-slate-800 px-3 py-2 text-xs font-medium text-slate-200 hover:bg-slate-700"
            >
              Chọn
            </button>
          </div>
          <select
            value={newSyncPeerId || onlinePeers[0]?.device_id || trustedPeers[0]?.device_id || ""}
            onChange={(e) => setNewSyncPeerId(e.target.value)}
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 text-xs text-slate-100 focus:border-[#00D4FF] focus:outline-none sm:col-span-3"
          >
            {onlinePeers.length === 0 && trustedPeers.length === 0 ? (
              <option value="">Chưa có thiết bị</option>
            ) : (
              [...onlinePeers, ...trustedPeers.filter((t) => !onlinePeers.some((o) => o.device_id === t.device_id))].map(
                (p) => (
                  <option key={p.device_id} value={p.device_id}>
                    {p.alias || p.device_name}
                  </option>
                ),
              )
            )}
          </select>
          <input
            type="text"
            value={newSyncIgnores}
            onChange={(e) => setNewSyncIgnores(e.target.value)}
            placeholder="Loại trừ: .git, node_modules..."
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 font-mono text-[11px] text-slate-300 focus:border-[#00D4FF] focus:outline-none sm:col-span-2"
          />
          <button
            type="button"
            disabled={saving || !newSyncDir.trim() || (!newSyncPeerId && onlinePeers.length === 0 && trustedPeers.length === 0)}
            onClick={() => void addSyncPair()}
            className="inline-flex cursor-pointer items-center justify-center gap-1 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:opacity-40 sm:col-span-2"
          >
            <Plus className="h-3.5 w-3.5" />
            Thêm cặp
          </button>
        </div>

        <div className="mt-2.5 flex flex-wrap items-center gap-3 text-xs text-slate-300">
          <select
            value={newSyncMode}
            onChange={(e) =>
              setNewSyncMode(e.target.value as "bidirectional" | "push_only" | "pull_only")
            }
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-1.5 text-xs text-slate-100 focus:border-[#00D4FF] focus:outline-none"
          >
            <option value="bidirectional">2 chiều (Bidirectional)</option>
            <option value="push_only">1 chiều: Chỉ đẩy đi (Push Only)</option>
            <option value="pull_only">1 chiều: Chỉ nhận về (Pull Only)</option>
          </select>
          <label className="inline-flex items-center gap-1.5">
            <span>Dừng nhận nếu trống &lt;</span>
            <input
              type="number"
              min={0}
              max={500}
              value={newMinFreeGb}
              onChange={(e) => setNewMinFreeGb(Number(e.target.value))}
              className="w-16 rounded-lg border border-slate-700/80 bg-[#060911] px-2 py-1 text-center font-mono text-xs text-cyan-300 focus:border-[#00D4FF] focus:outline-none"
            />
            <span>GB</span>
          </label>
          <label className="inline-flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              checked={newSyncDeletes}
              onChange={(e) => setNewSyncDeletes(e.target.checked)}
              className="h-3.5 w-3.5 accent-[#00D4FF]"
            />
            Đồng bộ cả thao tác xóa tệp (tự động lưu bản sao{" "}
            <code className="font-mono text-cyan-300">.conflict</code> nếu cả 2 máy sửa trùng khi
            ngoại tuyến)
          </label>
        </div>

        {(settings.sync_pairs ?? []).length > 0 && (
          <div className="mt-3 space-y-2">
            {(settings.sync_pairs ?? []).map((pair) => (
              <div
                key={pair.id}
                className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#060911]/85 px-3.5 py-2.5 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-white">{pair.peer_name}</span>
                    <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300">
                      ID: {pair.id}
                    </span>
                    <select
                      value={pair.sync_mode ?? "bidirectional"}
                      disabled={saving}
                      onChange={(e) => void updateSyncPairMode(pair.id, e.target.value)}
                      className="rounded bg-slate-900 px-1.5 py-0.5 text-[10px] text-cyan-200 focus:outline-none"
                    >
                      <option value="bidirectional">2 chiều</option>
                      <option value="push_only">Chỉ đẩy đi (Push)</option>
                      <option value="pull_only">Chỉ nhận về (Pull)</option>
                    </select>
                    <span className="rounded bg-slate-900 px-1.5 py-0.5 text-[10px] text-slate-400">
                      Min {pair.min_free_disk_gb ?? 2} GB
                    </span>
                    <label className="inline-flex cursor-pointer items-center gap-1 rounded bg-slate-900 px-1.5 py-0.5 text-[10px] text-slate-300 hover:text-cyan-200">
                      <input
                        type="checkbox"
                        checked={Boolean(pair.sync_deletes)}
                        disabled={saving}
                        onChange={() => void toggleSyncPairDeletes(pair.id)}
                        className="h-3 w-3 accent-[#00D4FF]"
                      />
                      Đồng bộ xóa
                    </label>
                  </div>
                  <p className="truncate font-mono text-[11px] text-slate-400">{pair.local_dir}</p>
                </div>
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    disabled={!pair.enabled || syncingPairId === pair.id}
                    onClick={async () => {
                      setSyncingPairId(pair.id);
                      try {
                        await onTriggerFolderSync(pair.id);
                      } finally {
                        setSyncingPairId(null);
                      }
                    }}
                    className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-cyan-500/15 px-2.5 py-1 text-[11px] font-medium text-cyan-300 hover:bg-cyan-500/25 disabled:opacity-40"
                  >
                    <RefreshCw className={`h-3 w-3 ${syncingPairId === pair.id ? "animate-spin" : ""}`} />
                    Đồng bộ ngay
                  </button>
                  <SwitchButton
                    checked={pair.enabled}
                    disabled={saving}
                    onChange={() => void toggleSyncPair(pair.id)}
                  />
                  <button
                    type="button"
                    onClick={() => void removeSyncPair(pair.id)}
                    className="cursor-pointer rounded-lg p-1.5 text-slate-400 hover:bg-rose-500/20 hover:text-rose-300"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}

        {/* Live Sync Activity Log */}
        <div className="mt-4 rounded-xl border border-slate-800/90 bg-[#060911]/75 p-3">
          <div className="mb-2 flex items-center justify-between gap-2">
            <p className="text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
              Nhật ký đồng bộ trực tiếp ({syncActivityLogs.length})
            </p>
            <button
              type="button"
              onClick={() => void onRefreshSyncLogs()}
              className="inline-flex cursor-pointer items-center gap-1 rounded-md px-2 py-0.5 text-[11px] text-cyan-300 hover:bg-cyan-500/15"
            >
              <RefreshCw className="h-3 w-3" />
              Làm mới
            </button>
          </div>
          {syncActivityLogs.length === 0 ? (
            <p className="text-[11px] text-slate-500">
              Chưa có hoạt động đồng bộ nào trong phiên làm việc này.
            </p>
          ) : (
            <div className="max-h-44 space-y-1.5 overflow-y-auto pr-1 text-[11px]">
              {syncActivityLogs.map((log, idx) => {
                const badgeStyle =
                  log.action === "conflict"
                    ? "bg-amber-500/20 text-amber-300"
                    : log.action === "delta"
                      ? "bg-cyan-500/20 text-cyan-200"
                      : log.action === "deleted"
                        ? "bg-rose-500/20 text-rose-300"
                        : log.action === "sent"
                          ? "bg-blue-500/20 text-blue-300"
                          : "bg-emerald-500/20 text-emerald-300";
                const badgeText =
                  log.action === "conflict"
                    ? "Xung đột"
                    : log.action === "delta"
                      ? "Delta"
                      : log.action === "deleted"
                        ? "Xóa"
                        : log.action === "sent"
                          ? "Gửi"
                          : "Nhận";
                return (
                  <div
                    key={`${log.timestamp}-${idx}`}
                    className="flex items-center justify-between gap-2 rounded-lg border border-slate-800/70 bg-[#0B101D]/80 px-2.5 py-1.5"
                  >
                    <div className="flex min-w-0 items-center gap-2">
                      <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-semibold ${badgeStyle}`}>
                        {badgeText}
                      </span>
                      <span className="truncate font-mono text-slate-200">{log.rel_path}</span>
                    </div>
                    <div className="flex shrink-0 items-center gap-2 text-[10px] text-slate-400">
                      <span className="hidden sm:inline">{log.detail}</span>
                      <span className="tabular-nums">{formatTimestamp(log.timestamp)}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* LAN Throughput & Latency Benchmark */}
      <div className="glass-panel rounded-2xl p-5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2">
              <Activity className="h-4 w-4 text-[#00D4FF]" />
              <h3 className="text-sm font-semibold text-white">
                Chẩn đoán &amp; Đo tốc độ mạng LAN (LAN Benchmark)
              </h3>
            </div>
            <p className="mt-0.5 text-xs text-slate-400">
              Bắn dữ liệu trực tiếp từ RAM qua 4 kênh TCP AES-256-GCM (không ghi ổ đĩa) để đo độ
              trễ RTT và phát hiện nghẽn Wi-Fi/cáp LAN.
            </p>
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <select
            value={effectiveBenchPeerId}
            onChange={(e) => setBenchPeerId(e.target.value)}
            className="min-w-[180px] flex-1 rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 text-xs text-slate-100 focus:border-[#00D4FF] focus:outline-none"
          >
            {onlinePeers.length === 0 ? (
              <option value="">Chưa có thiết bị trực tuyến</option>
            ) : (
              onlinePeers.map((p) => (
                <option key={p.device_id} value={p.device_id}>
                  {p.alias || p.device_name} ({p.ip})
                </option>
              ))
            )}
          </select>

          <select
            value={benchSizeMb}
            onChange={(e) => setBenchSizeMb(Number(e.target.value))}
            className="rounded-xl border border-slate-700/80 bg-[#060911] px-3 py-2 text-xs text-slate-100 focus:border-[#00D4FF] focus:outline-none"
          >
            <option value={64}>64 MB (Nhanh)</option>
            <option value={128}>128 MB (Chuẩn)</option>
            <option value={256}>256 MB (Chuyên sâu)</option>
          </select>

          <button
            type="button"
            disabled={!effectiveBenchPeerId || benchRunning}
            onClick={() => void handleRunBenchmark()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-4 py-2 text-xs font-semibold text-slate-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
          >
            <Activity className={`h-3.5 w-3.5 ${benchRunning ? "animate-pulse" : ""}`} />
            {benchRunning ? "Đang đo tốc độ..." : "Đo tốc độ LAN"}
          </button>

          <button
            type="button"
            disabled={exportingDiag}
            onClick={() => void handleExportDiag()}
            title="Xuất báo cáo JSON ẩn danh (không chứa Room Passphrase, khóa riêng hay nội dung Clipboard)"
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-800/90 px-3.5 py-2 text-xs font-medium text-slate-200 transition hover:border-cyan-400/50 hover:text-cyan-200 disabled:opacity-40"
          >
            <FileDown className="h-3.5 w-3.5 text-[#00D4FF]" />
            {exportingDiag ? "Đang xuất..." : "Xuất báo cáo ẩn danh"}
          </button>
        </div>

        {diagSavedPath && (
          <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-[11px] text-emerald-200">
            <span className="truncate font-mono">Đã xuất báo cáo chẩn đoán: {diagSavedPath}</span>
            <button
              type="button"
              onClick={() => onOpenDownloadFolder(diagSavedPath)}
              className="cursor-pointer font-semibold text-cyan-300 hover:underline"
            >
              Mở thư mục
            </button>
          </div>
        )}

        {benchError && (
          <p className="mt-2 text-xs text-rose-400">Lỗi đo tốc độ: {benchError}</p>
        )}

        {benchReport && (
          <div className="mt-3 rounded-xl border border-cyan-500/25 bg-[#060911]/90 p-3.5 text-xs">
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <div>
                <p className="text-[10px] text-slate-500 uppercase">Tốc độ thực tế</p>
                <p className="font-mono text-base font-bold text-[#00D4FF]">
                  {benchReport.throughput_mb_s.toFixed(1)} MB/s
                </p>
                <p className="font-mono text-[10px] text-slate-400">
                  {benchReport.throughput_mbps.toFixed(0)} Mbps
                </p>
              </div>
              <div>
                <p className="text-[10px] text-slate-500 uppercase">Độ trễ RTT</p>
                <p className="font-mono text-base font-bold text-emerald-300">
                  {benchReport.latency_ms.toFixed(2)} ms
                </p>
                <p className="font-mono text-[10px] text-slate-400">
                  Jitter ±{benchReport.jitter_ms.toFixed(2)} ms
                </p>
              </div>
              <div>
                <p className="text-[10px] text-slate-500 uppercase">Dữ liệu &amp; Luồng</p>
                <p className="font-mono text-sm font-semibold text-white">
                  {formatBytes(benchReport.bytes_sent)}
                </p>
                <p className="font-mono text-[10px] text-slate-400">
                  {benchReport.streams_used} luồng E2EE • {benchReport.duration_ms} ms
                </p>
              </div>
              <div>
                <p className="text-[10px] text-slate-500 uppercase">Thiết bị đích</p>
                <p className="truncate font-semibold text-white">{benchReport.peer_name}</p>
              </div>
            </div>
            <p className="mt-2.5 border-t border-slate-800/80 pt-2 text-[11px] text-cyan-200">
              {benchReport.diagnosis}
            </p>
          </div>
        )}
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
              <div className="space-y-2">
                {trustedPeers.map((tp) => {
                  const isEditing = editingPeerId === tp.device_id;
                  return (
                    <div
                      key={tp.device_id}
                      className="rounded-xl border border-slate-800/90 bg-[#060911] px-3 py-2.5 text-xs"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            {tp.pinned && <Pin className="h-3 w-3 shrink-0 text-[#00D4FF]" />}
                            <p className="truncate font-semibold text-white">
                              {tp.alias || tp.device_name}{" "}
                              {tp.alias && (
                                <span className="text-[10px] font-normal text-slate-400">
                                  ({tp.device_name})
                                </span>
                              )}{" "}
                              <span className="font-mono text-[10px] text-cyan-300">
                                ({tp.device_id})
                              </span>
                            </p>
                          </div>
                          <p className="truncate font-mono text-[10px] text-slate-500">
                            Ed25519: {tp.identity_pubkey_hex.slice(0, 24)}… • Ghim lúc{" "}
                            {formatTimestamp(tp.paired_at)}
                            {tp.custom_download_dir ? ` • Lưu riêng: ${tp.custom_download_dir}` : ""}
                          </p>
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => openRuleEditor(tp)}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-slate-800 px-2.5 py-1 text-[11px] font-medium text-cyan-200 hover:bg-slate-700"
                          >
                            {isEditing ? (
                              <ChevronUp className="h-3 w-3" />
                            ) : (
                              <ChevronDown className="h-3 w-3" />
                            )}
                            Quy tắc
                          </button>
                          <button
                            type="button"
                            onClick={() => void onRemoveTrustedPeer(tp.device_id)}
                            className="inline-flex cursor-pointer items-center gap-1 rounded-lg bg-rose-500/12 px-2.5 py-1 text-[11px] font-medium text-rose-300 hover:bg-rose-500/22"
                          >
                            <Trash2 className="h-3 w-3" />
                            Xóa khóa
                          </button>
                        </div>
                      </div>

                      {isEditing && (
                        <div className="mt-3 space-y-2.5 border-t border-slate-800/80 pt-3">
                          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                            <div>
                              <label className="mb-1 block text-[10px] text-slate-400">
                                Biệt danh hiển thị
                              </label>
                              <input
                                type="text"
                                value={ruleAlias}
                                onChange={(e) => setRuleAlias(e.target.value)}
                                placeholder={tp.device_name}
                                className="w-full rounded-lg border border-slate-700/80 bg-[#0B101D] px-2.5 py-1.5 text-xs text-white focus:border-[#00D4FF] focus:outline-none"
                              />
                            </div>
                            <div>
                              <label className="mb-1 block text-[10px] text-slate-400">
                                Chế độ tự động nhận
                              </label>
                              <select
                                value={ruleAutoAccept}
                                onChange={(e) =>
                                  setRuleAutoAccept(e.target.value as "default" | "always" | "ask")
                                }
                                className="w-full rounded-lg border border-slate-700/80 bg-[#0B101D] px-2.5 py-1.5 text-xs text-white focus:border-[#00D4FF] focus:outline-none"
                              >
                                <option value="default">Theo cài đặt chung</option>
                                <option value="always">Luôn tự động nhận</option>
                                <option value="ask">Luôn hỏi xác nhận</option>
                              </select>
                            </div>
                          </div>

                          <div>
                            <label className="mb-1 block text-[10px] text-slate-400">
                              Thư mục lưu tệp riêng cho thiết bị này
                            </label>
                            <div className="flex gap-1.5">
                              <input
                                type="text"
                                value={ruleDir}
                                onChange={(e) => setRuleDir(e.target.value)}
                                placeholder="Để trống = dùng thư mục mặc định"
                                className="min-w-0 flex-1 rounded-lg border border-slate-700/80 bg-[#0B101D] px-2.5 py-1.5 font-mono text-[11px] text-slate-200 focus:border-[#00D4FF] focus:outline-none"
                              />
                              <button
                                type="button"
                                onClick={async () => {
                                  const picked = await open({
                                    directory: true,
                                    multiple: false,
                                    title: `Chọn thư mục lưu riêng cho ${tp.device_name}`,
                                  });
                                  if (picked && typeof picked === "string") setRuleDir(picked);
                                }}
                                className="cursor-pointer rounded-lg bg-cyan-500/15 px-2.5 py-1.5 text-[11px] font-semibold text-cyan-300 hover:bg-cyan-500/25"
                              >
                                Chọn thư mục
                              </button>
                              {ruleDir && (
                                <button
                                  type="button"
                                  onClick={() => setRuleDir("")}
                                  className="cursor-pointer rounded-lg bg-slate-800 px-2.5 py-1.5 text-[11px] text-slate-300 hover:bg-slate-700"
                                >
                                  Mặc định
                                </button>
                              )}
                            </div>
                          </div>

                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-200">
                              <input
                                type="checkbox"
                                checked={rulePinned}
                                onChange={(e) => setRulePinned(e.target.checked)}
                                className="h-3.5 w-3.5 accent-[#00D4FF]"
                              />
                              Ghim thiết bị lên đầu danh sách Sidebar
                            </label>
                            <button
                              type="button"
                              disabled={saving}
                              onClick={() => void saveRuleEditor(tp.device_id)}
                              className="cursor-pointer rounded-lg bg-gradient-to-r from-[#00D4FF] to-[#2563EB] px-3 py-1.5 text-xs font-semibold text-slate-950 transition hover:brightness-110"
                            >
                              Lưu quy tắc
                            </button>
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })}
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
