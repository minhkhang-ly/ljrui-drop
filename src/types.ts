export interface LicenseStatus {
  is_licensed: boolean;
  hwid: string;
  network_fingerprint: string;
  license_id: string | null;
  owner: string | null;
  allowed_hwids: string[];
  expires_at: number | null;
  error: string | null;
}

export interface DeviceInfo {
  device_id: string;
  device_name: string;
  tcp_port: number;
  hwid: string;
}

export interface SecurityShieldStats {
  dropped_udp: number;
  rejected_tcp: number;
  total_blocked: number;
  last_blocked_ip: string | null;
  last_blocked_at: number | null;
}

export interface LanLinkInfo {
  interface_name: string;
  adapter_description: string;
  link_speed_mbps: number;
  is_wifi: boolean;
  theoretical_max_mb_s: number;
  tier: "ultra" | "fast" | "good" | "slow" | string;
  hint: string;
}

export interface TrustedPeer {
  device_id: string;
  device_name: string;
  identity_pubkey_hex: string;
  paired_at: number;
  alias?: string | null;
  custom_download_dir?: string | null;
  auto_accept_override?: boolean | null;
  pinned: boolean;
}

export interface SyncPairConfig {
  id: string;
  local_dir: string;
  peer_id: string;
  peer_name: string;
  enabled: boolean;
  ignore_patterns: string[];
  sync_deletes: boolean;
  sync_mode: "bidirectional" | "push_only" | "pull_only" | string;
  min_free_disk_gb: number;
}

export interface SmartRuleConfig {
  id: string;
  name: string;
  enabled: boolean;
  extension_filter: string;
  min_size_mb: number | null;
  max_size_mb: number | null;
  action: "skip" | "route_dir" | "auto_copy_text" | string;
  target_dir: string;
}

export interface ConfigProfile {
  id: string;
  name: string;
  room_passphrase: string;
  download_dir: string;
  hot_drop_dir: string;
  strict_tofu: boolean;
  focus_mode: boolean;
}

export interface DiagnosticBundleReport {
  saved_path: string;
  json: string;
}

export interface SyncActivityLog {
  timestamp: number;
  pair_id: string;
  action: "sent" | "received" | "deleted" | "conflict" | "delta" | string;
  rel_path: string;
  detail: string;
}

export interface PeerChatMessage {
  id: string;
  peer_id: string;
  direction: "sent" | "received";
  sender_name: string;
  text: string;
  timestamp: number;
}

export interface PendingSnipImage {
  width: number;
  height: number;
  png_base64: string;
}

export interface LanBenchmarkReport {
  peer_id: string;
  peer_name: string;
  latency_ms: number;
  jitter_ms: number;
  throughput_mb_s: number;
  throughput_mbps: number;
  bytes_sent: number;
  duration_ms: number;
  streams_used: number;
  diagnosis: string;
}

export interface IncompleteTransferInfo {
  checkpoint_path: string;
  part_path: string;
  file_name: string;
  downloaded_bytes: number;
  total_bytes: number;
  completed_chunks: number;
  total_chunks: number;
  percent: number;
  updated_at: number;
}

export interface PeerInfo {
  device_id: string;
  device_name: string;
  identity_pubkey_hex: string;
  ip: string;
  tcp_port: number;
  is_trusted: boolean;
  last_seen: number;
  online: boolean;
  alias?: string | null;
  pinned: boolean;
}

export interface FileOffer {
  relative_path: string;
  size: number;
  total_chunks: number;
}

export interface IncomingOfferEvent {
  transfer_id: string;
  peer_id: string;
  peer_name: string;
  files: FileOffer[];
  total_bytes: number;
  is_clipboard: boolean;
  clipboard_mime: string | null;
}

export type TransferDirection = "send" | "receive";
export type TransferStatus =
  | "pending"
  | "in_progress"
  | "paused"
  | "completed"
  | "failed"
  | "cancelled"
  | "rejected";

export interface TransferProgressEvent {
  transfer_id: string;
  direction: TransferDirection;
  peer_id: string;
  peer_name: string;
  file_name: string;
  file_count: number;
  bytes_transferred: number;
  total_bytes: number;
  percent: number;
  speed_mbps: number;
  eta_secs: number;
  status: TransferStatus;
  error: string | null;
  is_clipboard: boolean;
}

export interface TransferHistoryItem {
  id: string;
  direction: TransferDirection;
  peer_name: string;
  file_name: string;
  file_count: number;
  total_bytes: number;
  avg_speed_mbps: number;
  verified_blake3: boolean;
  status: TransferStatus;
  timestamp: number;
  saved_paths: string[];
  is_clipboard: boolean;
  quick_text?: string | null;
}

export interface ClipboardHistoryItem {
  id: string;
  direction: "local" | "sent" | "received" | string;
  peer_name: string | null;
  mime: string;
  preview: string;
  byte_len: number;
  timestamp: number;
  thumbnail_data_url: string | null;
}

export interface AppSettings {
  download_dir: string;
  auto_accept: boolean;
  auto_start: boolean;
  context_menu_enabled: boolean;
  live_clipboard_sync: boolean;
  sound_notifications: boolean;
  desktop_notifications: boolean;
  max_bandwidth_mbps: number;
  organize_by_date: boolean;
  hot_drop_enabled: boolean;
  hot_drop_dir: string;
  onboarding_completed: boolean;
  room_passphrase: string;
  strict_tofu: boolean;
  sync_pairs: SyncPairConfig[];
  focus_mode: boolean;
  smart_rules: SmartRuleConfig[];
  config_profiles: ConfigProfile[];
  active_profile_id: string | null;
}

export interface ClipboardNotice {
  transfer_id: string;
  peer_id: string;
  peer_name: string;
  mime: string;
  preview: string;
  byte_len: number;
  full_text?: string | null;
}

export interface QuickTextNotice {
  transfer_id: string;
  peer_id: string;
  peer_name: string;
  text: string;
  timestamp: number;
}

export interface WebDropFile {
  index: number;
  name: string;
  path: string;
  size: number;
}

export interface WebDropDeviceRequest {
  device_key: string;
  ip: string;
  device_label: string;
  user_agent: string;
  status: "pending" | "approved" | "denied" | string;
  requested_at: number;
}

export interface WebDropRememberedDevice {
  browser_id: string;
  device_label: string;
  user_agent: string;
  approved_at: number;
  expires_at: number;
}

export interface WebDropSessionInfo {
  url: string;
  port: number;
  token: string;
  qr_svg: string;
  files: WebDropFile[];
  expires_at: number;
  ttl_secs: number;
  is_https: boolean;
}

export interface WebDropReceivedNotice {
  file_name: string;
  saved_path: string;
  size: number;
  timestamp: number;
}

export interface AppUpdateReadyEvent {
  peer_name: string;
  version: string;
  staged_path: string;
  sha256: string;
}

export interface GithubUpdateInfo {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_name: string;
  release_notes: string;
  release_url: string;
  published_at: string | null;
  download_url: string | null;
  asset_name: string | null;
  asset_size: number | null;
  expected_sha256: string | null;
}

export interface GithubUpdateProgress {
  downloaded: number;
  total: number;
  percent: number;
}

export function extractFirstHttpUrl(text: string): string | null {
  const match = text.match(/https?:\/\/[^\s<>()]+/i);
  return match ? match[0] : null;
}

export interface SmartTextContext {
  url: string | null;
  otpOrToken: string | null;
  shortCommand: string | null;
  isCodeOrLong: boolean;
  suggestedFilename: string;
}

const CLI_PREFIX_RE =
  /^(?:\$\s*)?(?:git|npm|pnpm|yarn|npx|cargo|rustup|docker|kubectl|ssh|scp|curl|wget|winget|choco|pip|python|node|cd|powershell|pwsh)\s+/i;

export function detectSmartTextContext(text: string): SmartTextContext {
  const trimmed = text.trim();
  const url = extractFirstHttpUrl(trimmed);
  let otpOrToken: string | null = null;
  if (!url && /^[A-Z0-9-]{4,10}$/i.test(trimmed) && /\d/.test(trimmed)) {
    otpOrToken = trimmed;
  } else if (!url) {
    const otpPhrase = trimmed.match(/(?:otp|mã|code|pin|token)\s*[:#-]?\s*([A-Z0-9]{4,10})\b/i);
    if (otpPhrase && /\d/.test(otpPhrase[1])) {
      otpOrToken = otpPhrase[1];
    }
  }

  const singleLine = !trimmed.includes("\n");
  const shortCommand =
    !url && singleLine && trimmed.length <= 140 && CLI_PREFIX_RE.test(trimmed)
      ? trimmed.replace(/^\$\s*/, "")
      : null;

  const isCodeOrLong =
    trimmed.includes("```") ||
    trimmed.includes("\n") ||
    trimmed.length >= 80 ||
    /(=>|function\s+|const\s+|import\s+|class\s+|pub\s+fn\s+|def\s+|\{[\s\S]*\})/.test(trimmed);

  let suggestedFilename = "note.txt";
  if (/^\s*[\[{][\s\S]*[\]}]\s*$/.test(trimmed)) {
    suggestedFilename = "snippet.json";
  } else if (/\bpub\s+fn\b|\blet\s+mut\b/.test(trimmed)) {
    suggestedFilename = "snippet.rs";
  } else if (/\bdef\s+\w+\(|^\s*from\s+\w+\s+import\b/m.test(trimmed)) {
    suggestedFilename = "snippet.py";
  } else if (/\b(?:const|let|function|export|interface)\b|=>/.test(trimmed)) {
    suggestedFilename = "snippet.ts";
  } else if (isCodeOrLong) {
    suggestedFilename = "snippet.code";
  }

  return { url, otpOrToken, shortCommand, isCodeOrLong, suggestedFilename };
}

export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function formatEta(secs: number): string {
  if (!secs || secs <= 0) return "—";
  if (secs < 60) return `${secs}s`;
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  if (m < 60) return `${m}p ${s}s`;
  const h = Math.floor(m / 60);
  return `${h}g ${m % 60}p`;
}

export function formatTimestamp(unixSecs: number): string {
  const d = new Date(unixSecs * 1000);
  return d.toLocaleString("vi-VN", {
    hour: "2-digit",
    minute: "2-digit",
    day: "2-digit",
    month: "2-digit",
  });
}
