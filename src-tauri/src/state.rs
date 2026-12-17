use crate::sync_worker::SyncRuntime;
use crate::web_drop::WebDropHandle;
use arboard::{Clipboard, ImageData};
use base64::Engine as _;
use core_crypto::{derive_room_psk, network_psk_fingerprint};
use core_transfer::discovery::now_unix;
use core_transfer::engine::{
    evaluate_smart_rule, SmartRuleConfig, TransferEngine, TransferHistoryItem,
};
use platform_bridge::{native_platform, NativePlatform, PlatformProvider};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

const MAX_HISTORY_ITEMS: usize = 200;
pub const MAX_CLIPBOARD_HISTORY: usize = 20;
const MAX_CLIPBOARD_THUMB_BYTES: usize = 1024 * 1024; // 1 MB thumbnail cap for IPC preview

fn default_true() -> bool {
    true
}

pub fn default_sync_ignores() -> Vec<String> {
    vec![
        ".git".to_string(),
        "node_modules".to_string(),
        "target".to_string(),
        ".DS_Store".to_string(),
        "Thumbs.db".to_string(),
        "*.ljruidrop.part".to_string(),
        "*.ljruipart".to_string(),
        "*.tmp".to_string(),
    ]
}

fn default_sync_mode() -> String {
    "bidirectional".to_string()
}

fn default_min_free_gb() -> u64 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncPairConfig {
    pub id: String,
    pub local_dir: String,
    pub peer_id: String,
    pub peer_name: String,
    pub enabled: bool,
    #[serde(default = "default_sync_ignores")]
    pub ignore_patterns: Vec<String>,
    #[serde(default)]
    pub sync_deletes: bool,
    #[serde(default = "default_sync_mode")]
    pub sync_mode: String, // "bidirectional" | "push_only" | "pull_only"
    #[serde(default = "default_min_free_gb")]
    pub min_free_disk_gb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfigProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub room_passphrase: String,
    #[serde(default)]
    pub download_dir: String,
    #[serde(default)]
    pub hot_drop_dir: String,
    #[serde(default)]
    pub strict_tofu: bool,
    #[serde(default)]
    pub focus_mode: bool,
}

pub fn match_smart_rule<'a>(
    rules: &'a [SmartRuleConfig],
    file_name: &str,
    size_bytes: u64,
) -> Option<&'a SmartRuleConfig> {
    evaluate_smart_rule(rules, file_name, size_bytes)
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingSnipImage {
    pub width: u32,
    pub height: u32,
    pub png_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub download_dir: String,
    pub auto_accept: bool,
    pub auto_start: bool,
    pub context_menu_enabled: bool,
    #[serde(default)]
    pub live_clipboard_sync: bool,
    #[serde(default = "default_true")]
    pub sound_notifications: bool,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    #[serde(default)]
    pub max_bandwidth_mbps: u64,
    #[serde(default)]
    pub organize_by_date: bool,
    #[serde(default)]
    pub hot_drop_enabled: bool,
    #[serde(default)]
    pub hot_drop_dir: String,
    #[serde(default = "default_true")]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub room_passphrase: String,
    #[serde(default)]
    pub strict_tofu: bool,
    #[serde(default)]
    pub sync_pairs: Vec<SyncPairConfig>,
    #[serde(default)]
    pub focus_mode: bool,
    #[serde(default)]
    pub smart_rules: Vec<SmartRuleConfig>,
    #[serde(default)]
    pub config_profiles: Vec<ConfigProfile>,
    #[serde(default)]
    pub active_profile_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicenseStatus {
    pub is_licensed: bool,
    pub hwid: String,
    pub network_fingerprint: String,
    pub license_id: Option<String>,
    pub owner: Option<String>,
    pub allowed_hwids: Vec<String>,
    pub expires_at: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub tcp_port: u16,
    pub hwid: String,
}

/// DTO sent to frontend for the RAM-only 20-item clipboard ring buffer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardHistoryItemDto {
    pub id: String,
    pub direction: String,
    pub peer_name: Option<String>,
    pub mime: String,
    pub preview: String,
    pub byte_len: usize,
    pub timestamp: u64,
    pub thumbnail_data_url: Option<String>,
}

struct ClipboardHistoryEntry {
    dto: ClipboardHistoryItemDto,
    hash: [u8; 32],
    payload: Vec<u8>,
}

/// Strict RAM-only ring buffer holding at most 20 clipboard entries (never written to disk).
pub struct ClipboardRingBuffer {
    entries: RwLock<VecDeque<ClipboardHistoryEntry>>,
}

impl Default for ClipboardRingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardRingBuffer {
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(VecDeque::with_capacity(MAX_CLIPBOARD_HISTORY)),
        }
    }

    pub fn record(
        &self,
        direction: &str,
        peer_name: Option<String>,
        mime: String,
        payload: Vec<u8>,
    ) -> Vec<ClipboardHistoryItemDto> {
        if payload.is_empty() {
            return self.list();
        }
        let hash = clipboard_payload_hash(&mime, &payload);
        let byte_len = payload.len();
        let preview = if mime.starts_with("image/") {
            format!("Ảnh PNG ({} KB)", byte_len.div_ceil(1024))
        } else {
            let txt = String::from_utf8_lossy(&payload);
            let mut s: String = txt.chars().take(180).collect();
            if txt.chars().count() > 180 {
                s.push('…');
            }
            s
        };
        let thumbnail_data_url = if mime == "image/png" && byte_len <= MAX_CLIPBOARD_THUMB_BYTES {
            let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);
            Some(format!("data:image/png;base64,{}", encoded))
        } else {
            None
        };

        let mut guard = self.entries.write().unwrap();
        // Deduplicate if the newest item already has the identical hash
        if let Some(front) = guard.front() {
            if front.hash == hash {
                return guard.iter().map(|e| e.dto.clone()).collect();
            }
        }
        // Remove any older duplicate of the exact same payload so it bubbles to the top
        guard.retain(|e| e.hash != hash);

        let entry = ClipboardHistoryEntry {
            dto: ClipboardHistoryItemDto {
                id: Uuid::new_v4().to_string(),
                direction: direction.to_string(),
                peer_name,
                mime,
                preview,
                byte_len,
                timestamp: now_unix(),
                thumbnail_data_url,
            },
            hash,
            payload,
        };
        guard.push_front(entry);
        while guard.len() > MAX_CLIPBOARD_HISTORY {
            guard.pop_back();
        }
        guard.iter().map(|e| e.dto.clone()).collect()
    }

    pub fn list(&self) -> Vec<ClipboardHistoryItemDto> {
        self.entries
            .read()
            .unwrap()
            .iter()
            .map(|e| e.dto.clone())
            .collect()
    }

    pub fn get_payload(&self, id: &str) -> Option<(String, Vec<u8>)> {
        self.entries
            .read()
            .unwrap()
            .iter()
            .find(|e| e.dto.id == id)
            .map(|e| (e.dto.mime.clone(), e.payload.clone()))
    }

    pub fn clear(&self) -> Vec<ClipboardHistoryItemDto> {
        let mut guard = self.entries.write().unwrap();
        guard.clear();
        Vec::new()
    }
}

#[derive(Debug, Clone)]
struct WatchedFileState {
    size: u64,
    mtime_secs: u64,
    stable_ticks: u8,
    dispatched: bool,
}

/// Stability-gated polling tracker for the Hot Drop Folder watcher.
/// Waits for new files to remain unchanged across two scans before dispatching.
#[derive(Default)]
pub struct HotDropTracker {
    watched_dir: Option<PathBuf>,
    files: HashMap<PathBuf, WatchedFileState>,
}

fn is_hot_drop_ignored(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return true;
    };
    let lower = name.to_ascii_lowercase();
    lower.starts_with('.')
        || lower.starts_with("~$")
        || lower.ends_with(".part")
        || lower.ends_with(".tmp")
        || lower.ends_with(".temp")
        || lower.ends_with(".crdownload")
        || lower.ends_with(".download")
        || lower.ends_with(".ljruipart")
        || lower.ends_with(".ljruidrop.meta")
        || lower == "desktop.ini"
        || lower == "thumbs.db"
}

fn file_sig(meta: &fs::Metadata) -> (u64, u64) {
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (size, mtime)
}

impl HotDropTracker {
    pub fn reset(&mut self) {
        self.watched_dir = None;
        self.files.clear();
    }

    /// Scans `dir`; on first scan of a new directory, seeds existing files as already dispatched
    /// so enabling Hot Drop never accidentally re-sends old files.
    pub fn poll_ready_files(&mut self, dir: &Path) -> Vec<PathBuf> {
        if !dir.is_dir() {
            return Vec::new();
        }
        let dir_changed = self.watched_dir.as_deref() != Some(dir);
        if dir_changed {
            self.watched_dir = Some(dir.to_path_buf());
            self.files.clear();
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if is_hot_drop_ignored(&path) {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata() {
                        if meta.is_file() {
                            let (size, mtime_secs) = file_sig(&meta);
                            self.files.insert(
                                path,
                                WatchedFileState {
                                    size,
                                    mtime_secs,
                                    stable_ticks: 2,
                                    dispatched: true,
                                },
                            );
                        }
                    }
                }
            }
            return Vec::new();
        }

        let mut present = HashSet::new();
        let mut ready = Vec::new();

        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_hot_drop_ignored(&path) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                present.insert(path.clone());
                let (size, mtime_secs) = file_sig(&meta);
                if size == 0 {
                    continue;
                }

                match self.files.get_mut(&path) {
                    Some(st) => {
                        if st.size == size && st.mtime_secs == mtime_secs {
                            if !st.dispatched {
                                st.stable_ticks = st.stable_ticks.saturating_add(1);
                                if st.stable_ticks >= 1 {
                                    st.dispatched = true;
                                    ready.push(path);
                                }
                            }
                        } else {
                            // File was modified or still being copied -> reset stability counter
                            st.size = size;
                            st.mtime_secs = mtime_secs;
                            st.stable_ticks = 0;
                            st.dispatched = false;
                        }
                    }
                    None => {
                        self.files.insert(
                            path,
                            WatchedFileState {
                                size,
                                mtime_secs,
                                stable_ticks: 0,
                                dispatched: false,
                            },
                        );
                    }
                }
            }
        }

        self.files.retain(|p, _| present.contains(p));
        ready
    }
}

pub struct AppState {
    pub platform: NativePlatform,
    pub app_data_dir: PathBuf,
    pub engine: TransferEngine,
    pub settings: RwLock<AppSettings>,
    pub history: RwLock<Vec<TransferHistoryItem>>,
    pub clipboard_history: ClipboardRingBuffer,
    pub hot_drop_tracker: Mutex<HotDropTracker>,
    pub pending_send_paths: Mutex<Vec<String>>,
    pub last_clipboard_hash: Arc<Mutex<Option<[u8; 32]>>>,
    pub selected_peer_id: RwLock<Option<String>>,
    pub selected_target_ids: RwLock<Vec<String>>,
    pub web_drop: tokio::sync::Mutex<Option<WebDropHandle>>,
    pub pending_snip: Mutex<Option<PendingSnipImage>>,
    pub pending_snip_rgba: Mutex<Option<(u32, u32, Vec<u8>)>>,
    pub sync_runtime: Arc<SyncRuntime>,
}

impl AppState {
    pub fn settings_path(app_data_dir: &Path) -> PathBuf {
        app_data_dir.join("settings.json")
    }

    pub fn license_path(&self) -> PathBuf {
        self.app_data_dir.join("license.lic")
    }

    pub fn history_path(&self) -> PathBuf {
        self.app_data_dir.join("history.json")
    }

    pub fn load_settings(platform: &NativePlatform, app_data_dir: &Path) -> AppSettings {
        let path = Self::settings_path(app_data_dir);
        let default_download_pb = platform.get_default_download_dir();
        let default_download = default_download_pb.to_string_lossy().to_string();
        let default_hot_drop = default_download_pb
            .join("HotDrop")
            .to_string_lossy()
            .to_string();

        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut s) = serde_json::from_str::<AppSettings>(&raw) {
                if s.download_dir.trim().is_empty() {
                    s.download_dir = default_download;
                }
                if s.hot_drop_dir.trim().is_empty() {
                    s.hot_drop_dir = default_hot_drop;
                }
                s.auto_start = platform.is_auto_start_enabled();
                s.context_menu_enabled = platform.is_context_menu_enabled();
                return s;
            }
        }

        AppSettings {
            download_dir: default_download,
            auto_accept: true,
            auto_start: platform.is_auto_start_enabled(),
            context_menu_enabled: platform.is_context_menu_enabled(),
            live_clipboard_sync: false,
            sound_notifications: true,
            desktop_notifications: true,
            max_bandwidth_mbps: 0,
            organize_by_date: false,
            hot_drop_enabled: false,
            hot_drop_dir: default_hot_drop,
            onboarding_completed: false,
            room_passphrase: String::new(),
            strict_tofu: false,
            sync_pairs: Vec::new(),
            focus_mode: false,
            smart_rules: Vec::new(),
            config_profiles: Vec::new(),
            active_profile_id: None,
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), String> {
        let path = Self::settings_path(&self.app_data_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }

    pub fn load_history(app_data_dir: &Path) -> Vec<TransferHistoryItem> {
        let path = app_data_dir.join("history.json");
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<TransferHistoryItem>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn push_history(&self, item: TransferHistoryItem) -> Vec<TransferHistoryItem> {
        let mut guard = self.history.write().unwrap();
        guard.insert(0, item);
        if guard.len() > MAX_HISTORY_ITEMS {
            guard.truncate(MAX_HISTORY_ITEMS);
        }
        let snapshot = guard.clone();
        drop(guard);

        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let _ = fs::write(self.history_path(), json);
        }
        snapshot
    }

    pub fn clear_history(&self) -> Vec<TransferHistoryItem> {
        let mut guard = self.history.write().unwrap();
        guard.clear();
        drop(guard);
        let _ = fs::write(self.history_path(), "[]");
        Vec::new()
    }

    pub fn resolve_target_peer_id(&self) -> Option<String> {
        self.resolve_target_peer_ids().into_iter().next()
    }

    pub fn resolve_target_peer_ids(&self) -> Vec<String> {
        let peers = self.engine.list_peers();
        let selected_list = self.selected_target_ids.read().unwrap().clone();
        let mut resolved: Vec<String> = selected_list
            .into_iter()
            .filter(|id| peers.iter().any(|p| p.device_id == *id && p.online))
            .collect();
        if !resolved.is_empty() {
            return resolved;
        }
        if let Some(selected) = self.selected_peer_id.read().unwrap().clone() {
            if peers.iter().any(|p| p.device_id == selected && p.online) {
                resolved.push(selected);
                return resolved;
            }
        }
        if let Some(first) = peers.into_iter().find(|p| p.online && p.is_trusted) {
            resolved.push(first.device_id);
        }
        resolved
    }

    pub fn check_license(&self) -> LicenseStatus {
        let hwid = self
            .platform
            .get_hwid()
            .unwrap_or_else(|_| "LD-UNAVAILABLE".to_string());
        let passphrase = self.settings.read().unwrap().room_passphrase.clone();
        let psk = derive_room_psk(&passphrase);
        let network_fingerprint = network_psk_fingerprint(&psk);

        LicenseStatus {
            is_licensed: true,
            hwid,
            network_fingerprint,
            license_id: Some("PORTABLE-PSK-256".to_string()),
            owner: Some("Ly Minh Khang — Portable Private Build".to_string()),
            allowed_hwids: Vec::new(),
            expires_at: None,
            error: None,
        }
    }
}

pub fn new_platform() -> NativePlatform {
    native_platform()
}

/// Computes a BLAKE3 hash over `(mime, data)` used for clipboard echo-loop prevention.
pub fn clipboard_payload_hash(mime: &str, data: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(mime.as_bytes());
    hasher.update(&[0u8]);
    hasher.update(data);
    *hasher.finalize().as_bytes()
}

/// Encodes an RGBA8 image buffer into PNG bytes.
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("Lỗi mã hóa ảnh PNG: {}", e))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| format!("Lỗi ghi dữ liệu ảnh PNG: {}", e))?;
    }
    Ok(png_bytes)
}

/// Crops an `(x, y, width, height)` region from a raw RGBA8 buffer and encodes as PNG.
pub fn crop_rgba_region(
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    if src_w == 0 || src_h == 0 || rgba.len() < (src_w as usize) * (src_h as usize) * 4 {
        return Err("Ảnh chụp màn hình không hợp lệ".to_string());
    }
    let rx = x.min(src_w.saturating_sub(1));
    let ry = y.min(src_h.saturating_sub(1));
    let rw = width.max(1).min(src_w - rx);
    let rh = height.max(1).min(src_h - ry);

    let mut cropped = Vec::with_capacity((rw as usize) * (rh as usize) * 4);
    let stride = (src_w as usize) * 4;
    let row_bytes = (rw as usize) * 4;
    for row in 0..rh {
        let start = ((ry + row) as usize) * stride + (rx as usize) * 4;
        cropped.extend_from_slice(&rgba[start..start + row_bytes]);
    }
    encode_rgba_to_png(rw, rh, &cropped)
}

/// Reads either an image (encoded as PNG) or UTF-8 text from the OS clipboard.
pub fn read_clipboard_payload() -> Result<(String, Vec<u8>), String> {
    let mut cb = Clipboard::new().map_err(|e| format!("Không thể truy cập Clipboard: {}", e))?;

    if let Ok(img) = cb.get_image() {
        let png_bytes = encode_rgba_to_png(img.width as u32, img.height as u32, &img.bytes)?;
        return Ok(("image/png".to_string(), png_bytes));
    }

    if let Ok(text) = cb.get_text() {
        if !text.is_empty() {
            return Ok(("text/plain".to_string(), text.into_bytes()));
        }
    }

    Err("Clipboard đang trống (không có văn bản hoặc hình ảnh)".to_string())
}

/// Writes received text or PNG image payload directly into the OS clipboard.
pub fn write_clipboard_payload(mime: &str, data: &[u8]) -> Result<(), String> {
    let mut cb = Clipboard::new().map_err(|e| format!("Không thể truy cập Clipboard: {}", e))?;
    if mime.starts_with("image/") {
        let decoder = png::Decoder::new(Cursor::new(data));
        let mut reader = decoder
            .read_info()
            .map_err(|e| format!("Lỗi đọc ảnh PNG từ clipboard: {}", e))?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("Lỗi giải mã khung ảnh PNG: {}", e))?;
        let bytes = &buf[..info.buffer_size()];

        let rgba: Vec<u8> = match info.color_type {
            png::ColorType::Rgba => bytes.to_vec(),
            png::ColorType::Rgb => bytes
                .chunks_exact(3)
                .flat_map(|px| [px[0], px[1], px[2], 255])
                .collect(),
            other => return Err(format!("Định dạng màu PNG không hỗ trợ: {:?}", other)),
        };

        cb.set_image(ImageData {
            width: info.width as usize,
            height: info.height as usize,
            bytes: Cow::Owned(rgba),
        })
        .map_err(|e| format!("Lỗi ghi ảnh vào Clipboard: {}", e))?;
    } else {
        let text = String::from_utf8_lossy(data).to_string();
        cb.set_text(text)
            .map_err(|e| format!("Lỗi ghi văn bản vào Clipboard: {}", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_hash_distinguishes_mime_and_content() {
        let h1 = clipboard_payload_hash("text/plain", b"hello");
        let h2 = clipboard_payload_hash("text/plain", b"hello");
        let h3 = clipboard_payload_hash("image/png", b"hello");
        let h4 = clipboard_payload_hash("text/plain", b"world");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_ne!(h1, h4);
    }

    #[test]
    fn clipboard_ring_buffer_caps_at_20_evicts_oldest_and_deduplicates() {
        let ring = ClipboardRingBuffer::new();
        for i in 0..25 {
            ring.record(
                "sent",
                Some("PC".to_string()),
                "text/plain".to_string(),
                format!("clip-item-{}", i).into_bytes(),
            );
        }
        let items = ring.list();
        assert_eq!(items.len(), MAX_CLIPBOARD_HISTORY);
        assert_eq!(items[0].preview, "clip-item-24");
        assert_eq!(items[19].preview, "clip-item-5");

        // Duplicate payload of newest does not increase length
        ring.record(
            "sent",
            Some("PC".to_string()),
            "text/plain".to_string(),
            b"clip-item-24".to_vec(),
        );
        assert_eq!(ring.list().len(), MAX_CLIPBOARD_HISTORY);

        // Retrieving payload works from RAM
        let (mime, data) = ring.get_payload(&items[0].id).expect("payload in RAM");
        assert_eq!(mime, "text/plain");
        assert_eq!(data, b"clip-item-24");

        // Clear wipes RAM ring buffer completely
        assert!(ring.clear().is_empty());
        assert!(ring.list().is_empty());
    }

    #[test]
    fn hot_drop_tracker_seeds_existing_waits_for_stability_and_ignores_temp_files() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_hotdrop_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("old.txt");
        fs::write(&existing, b"already-here").unwrap();

        let mut tracker = HotDropTracker::default();
        // First scan seeds existing files without dispatching
        assert!(tracker.poll_ready_files(&dir).is_empty());
        assert!(tracker.poll_ready_files(&dir).is_empty());

        // Temp/partial files are ignored
        let temp_file = dir.join("copying.tmp");
        fs::write(&temp_file, b"in-progress").unwrap();
        assert!(tracker.poll_ready_files(&dir).is_empty());
        assert!(tracker.poll_ready_files(&dir).is_empty());

        // New real file appears: first poll observes it, second poll dispatches once stable
        let fresh = dir.join("report.pdf");
        fs::write(&fresh, b"pdf-bytes-1234").unwrap();
        assert!(tracker.poll_ready_files(&dir).is_empty());

        let ready = tracker.poll_ready_files(&dir);
        assert_eq!(ready, vec![fresh.clone()]);

        // Third poll does not double-dispatch the same file
        assert!(tracker.poll_ready_files(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_settings_marks_new_install_for_onboarding_and_preserves_legacy() {
        let platform = native_platform();
        let dir = std::env::temp_dir().join(format!("ljruidrop_settings_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let fresh = AppState::load_settings(&platform, &dir);
        assert!(!fresh.onboarding_completed);

        let legacy_json = r#"{
            "download_dir": "C:\\Downloads",
            "auto_accept": true,
            "auto_start": false,
            "context_menu_enabled": false
        }"#;
        fs::write(AppState::settings_path(&dir), legacy_json).unwrap();
        let legacy = AppState::load_settings(&platform, &dir);
        assert!(legacy.onboarding_completed);

        let _ = fs::remove_dir_all(&dir);
    }
}
