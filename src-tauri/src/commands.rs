use crate::github_update::{
    check_latest_release, download_and_verify_update, GithubUpdateInfo,
};
use crate::state::{
    clipboard_payload_hash, crop_rgba_region, read_clipboard_payload, write_clipboard_payload,
    AppSettings, AppState, ClipboardHistoryItemDto, DeviceInfo, LicenseStatus, PendingSnipImage,
};
use crate::sync_worker::SyncActivityLog;
use crate::web_drop::{
    load_remembered_devices, revoke_remembered_browser, start_web_drop_server,
    WebDropDeviceRequest, WebDropFile, WebDropRememberedDevice, WebDropSessionInfo,
    DEFAULT_WEB_DROP_PORT, WEB_DROP_TTL_SECS,
};
use crate::{
    broadcast_clipboard_hotkey, open_region_snipper, seed_clipboard_hash,
    send_desktop_notification, show_main_window, AppUpdateReadyPayload,
};
use base64::Engine as _;
use core_crypto::license::verify_license;
use core_crypto::{derive_room_psk, network_psk_fingerprint, sha256_file_hex};
use core_transfer::discovery::{list_local_lan_ips, now_unix, PeerInfo};
use core_transfer::engine::{
    IncompleteTransferInfo, LanBenchmarkReport, SecurityShieldStats, TransferDirection,
    TransferHistoryItem, TransferStatus,
};
use core_transfer::pairing::TrustedPeer;
use platform_bridge::{LanLinkInfo, PlatformProvider};
use std::fs;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_THUMBNAIL_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

#[tauri::command]
pub fn get_app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn get_license_status(state: State<'_, AppState>) -> LicenseStatus {
    state.check_license()
}

#[tauri::command]
pub fn get_hwid(state: State<'_, AppState>) -> Result<String, String> {
    state.platform.get_hwid().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_device_info(state: State<'_, AppState>) -> DeviceInfo {
    let hwid = state
        .platform
        .get_hwid()
        .unwrap_or_else(|_| "LD-UNAVAILABLE".to_string());
    DeviceInfo {
        device_id: state.engine.device_id(),
        device_name: state.engine.device_name().to_string(),
        tcp_port: state.engine.tcp_port(),
        hwid,
    }
}

#[tauri::command]
pub fn get_security_shield_stats(state: State<'_, AppState>) -> SecurityShieldStats {
    state.engine.security_shield_stats()
}

#[tauri::command]
pub async fn get_lan_link_info(state: State<'_, AppState>) -> Result<Option<LanLinkInfo>, String> {
    let platform = state.platform.clone();
    let info = tokio::task::spawn_blocking(move || platform.get_lan_link_info())
        .await
        .map_err(|e| e.to_string())?;
    if let Some(ref link) = info {
        state
            .engine
            .adapt_parallel_streams_from_link(link.link_speed_mbps, link.is_wifi);
    }
    Ok(info)
}

#[tauri::command]
pub fn get_adaptive_streams(state: State<'_, AppState>) -> u8 {
    state.engine.preferred_parallel_streams()
}

#[tauri::command]
pub fn import_license(path: String, state: State<'_, AppState>) -> Result<LicenseStatus, String> {
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Không thể đọc file license '{}': {}", path, e))?;
    let hwid = state.platform.get_hwid().map_err(|e| e.to_string())?;

    verify_license(&raw, &hwid).map_err(|e| format!("License không hợp lệ: {}", e))?;

    fs::create_dir_all(&state.app_data_dir).map_err(|e| e.to_string())?;
    fs::write(state.license_path(), raw).map_err(|e| e.to_string())?;
    Ok(state.check_license())
}

#[tauri::command]
pub fn get_peers(state: State<'_, AppState>) -> Vec<PeerInfo> {
    state.engine.list_peers()
}

#[tauri::command]
pub fn set_selected_peer(peer_id: Option<String>, state: State<'_, AppState>) {
    *state.selected_peer_id.write().unwrap() = peer_id.clone();
    let mut targets = state.selected_target_ids.write().unwrap();
    if let Some(id) = peer_id {
        if targets.is_empty() {
            *targets = vec![id];
        }
    } else {
        targets.clear();
    }
}

#[tauri::command]
pub fn set_selected_peers(peer_ids: Vec<String>, state: State<'_, AppState>) {
    *state.selected_peer_id.write().unwrap() = peer_ids.first().cloned();
    *state.selected_target_ids.write().unwrap() = peer_ids;
}

#[tauri::command]
pub fn get_trusted_peers(state: State<'_, AppState>) -> Vec<TrustedPeer> {
    state.engine.list_trusted_peers()
}

#[tauri::command]
pub fn trust_peer_direct(peer_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .engine
        .trust_peer_direct(&peer_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_trusted_peer(device_id: String, state: State<'_, AppState>) -> Vec<TrustedPeer> {
    state.engine.remove_trusted_peer(&device_id);
    state.engine.list_trusted_peers()
}

#[tauri::command]
pub fn update_trusted_peer_rules(
    device_id: String,
    alias: Option<String>,
    custom_download_dir: Option<String>,
    auto_accept_override: Option<bool>,
    pinned: bool,
    state: State<'_, AppState>,
) -> Result<Vec<TrustedPeer>, String> {
    if let Some(ref dir) = custom_download_dir {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            fs::create_dir_all(trimmed)
                .map_err(|e| format!("Thư mục lưu riêng không hợp lệ: {}", e))?;
        }
    }
    state
        .engine
        .update_trusted_peer_rules(
            &device_id,
            alias,
            custom_download_dir,
            auto_accept_override,
            pinned,
        )
        .map_err(|e| e.to_string())?;
    Ok(state.engine.list_trusted_peers())
}

#[tauri::command]
pub async fn request_pairing(peer_id: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .engine
        .request_pairing(&peer_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn confirm_pairing(
    peer_id: String,
    pin: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .engine
        .confirm_pairing(&peer_id, &pin)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_paths(
    peer_id: String,
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    state
        .engine
        .send_paths(&peer_id, path_bufs)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_clipboard(
    peer_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (mime, data) = tokio::task::spawn_blocking(read_clipboard_payload)
        .await
        .map_err(|e| e.to_string())??;
    *state.last_clipboard_hash.lock().unwrap() = Some(clipboard_payload_hash(&mime, &data));

    let peer_name = state
        .engine
        .list_peers()
        .into_iter()
        .find(|p| p.device_id == peer_id)
        .map(|p| p.device_name);
    let updated_ring =
        state
            .clipboard_history
            .record("sent", peer_name, mime.clone(), data.clone());
    let _ = app.emit("ljruidrop://clipboard-history-updated", updated_ring);

    state
        .engine
        .send_clipboard(&peer_id, mime, data)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_clipboard_history(state: State<'_, AppState>) -> Vec<ClipboardHistoryItemDto> {
    state.clipboard_history.list()
}

#[tauri::command]
pub async fn restore_clipboard_history_item(
    id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let Some((mime, data)) = state.clipboard_history.get_payload(&id) else {
        return Err("Mục Clipboard không còn trong RAM".to_string());
    };
    *state.last_clipboard_hash.lock().unwrap() = Some(clipboard_payload_hash(&mime, &data));
    tokio::task::spawn_blocking(move || write_clipboard_payload(&mime, &data))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn resend_clipboard_history_item(
    id: String,
    peer_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let Some((mime, data)) = state.clipboard_history.get_payload(&id) else {
        return Err("Mục Clipboard không còn trong RAM".to_string());
    };
    state
        .engine
        .send_clipboard(&peer_id, mime, data)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_clipboard_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Vec<ClipboardHistoryItemDto> {
    let empty = state.clipboard_history.clear();
    let _ = app.emit("ljruidrop://clipboard-history-updated", empty.clone());
    empty
}

#[tauri::command]
pub async fn send_quick_text(
    peer_id: String,
    text: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state
        .engine
        .send_quick_text(&peer_id, text)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("Chỉ cho phép mở đường dẫn http:// hoặc https://".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Đường dẫn chứa ký tự không hợp lệ".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn respond_to_offer(
    transfer_id: String,
    accept: bool,
    skipped_file_indices: Option<Vec<u32>>,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state
        .engine
        .respond_to_offer(&transfer_id, accept, skipped_file_indices.unwrap_or_default())
        .await)
}

#[tauri::command]
pub async fn pause_transfer(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state.engine.pause_transfer(&transfer_id).await)
}

#[tauri::command]
pub async fn resume_transfer(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state.engine.resume_transfer(&transfer_id).await)
}

#[tauri::command]
pub async fn cancel_transfer(
    transfer_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    Ok(state.engine.cancel_transfer(&transfer_id).await)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.settings.read().unwrap().clone()
}

#[tauri::command]
pub fn apply_config_profile(
    profile_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    let mut next = state.settings.read().unwrap().clone();
    let Some(profile) = next
        .config_profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
    else {
        return Err("Không tìm thấy hồ sơ cấu hình".to_string());
    };
    next.room_passphrase = profile.room_passphrase;
    if !profile.download_dir.trim().is_empty() {
        next.download_dir = profile.download_dir;
    }
    if !profile.hot_drop_dir.trim().is_empty() {
        next.hot_drop_dir = profile.hot_drop_dir;
    }
    next.strict_tofu = profile.strict_tofu;
    next.focus_mode = profile.focus_mode;
    next.active_profile_id = Some(profile.id);
    apply_and_save_settings(next, &app, &state)
}

fn mask_ip_for_diagnostics(ip: &str) -> String {
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() == 4 {
        format!("{}.{}.{}.*", parts[0], parts[1], parts[2])
    } else {
        "masked".to_string()
    }
}

fn redact_rel_path_ext(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|ext| format!("[redacted].{}", ext))
        .unwrap_or_else(|| "[redacted]".to_string())
}

#[tauri::command]
pub async fn export_diagnostic_bundle(
    save_path: Option<String>,
    state: State<'_, AppState>,
) -> Result<DiagnosticBundleReport, String> {
    let platform = state.platform.clone();
    let lan_link = tokio::task::spawn_blocking(move || platform.get_lan_link_info())
        .await
        .map_err(|e| e.to_string())?;
    let mut shield = state.engine.security_shield_stats();
    shield.last_blocked_ip = shield.last_blocked_ip.as_deref().map(mask_ip_for_diagnostics);

    let peers = state.engine.list_peers();
    let online_peers = peers.iter().filter(|p| p.online).count();
    let trusted_peers = state.engine.list_trusted_peers().len();
    let local_ips: Vec<String> = list_local_lan_ips()
        .into_iter()
        .map(|ip| mask_ip_for_diagnostics(&ip))
        .collect();
    let settings = state.settings.read().unwrap().clone();
    let sync_logs: Vec<serde_json::Value> = state
        .sync_runtime
        .get_activity_logs()
        .into_iter()
        .take(20)
        .map(|l| {
            serde_json::json!({
                "timestamp": l.timestamp,
                "pair_id": l.pair_id,
                "action": l.action,
                "file_ext": redact_rel_path_ext(&l.rel_path),
            })
        })
        .collect();
    let incomplete_count = state.engine.list_incomplete_transfers().len();
    let ts = now_unix();

    let bundle = serde_json::json!({
        "app": "LjruiDrop",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "exported_at": ts,
        "network": {
            "tcp_port": state.engine.tcp_port(),
            "udp_port": 47821,
            "web_drop_port": DEFAULT_WEB_DROP_PORT,
            "masked_local_ips": local_ips,
            "adaptive_streams": state.engine.preferred_parallel_streams(),
            "lan_link": lan_link,
        },
        "peers": {
            "online_count": online_peers,
            "discovered_count": peers.len(),
            "trusted_count": trusted_peers,
        },
        "security_shield": shield,
        "settings_summary": {
            "auto_accept": settings.auto_accept,
            "strict_tofu": settings.strict_tofu,
            "has_custom_room_passphrase": !settings.room_passphrase.trim().is_empty(),
            "max_bandwidth_mbps": settings.max_bandwidth_mbps,
            "organize_by_date": settings.organize_by_date,
            "live_clipboard_sync": settings.live_clipboard_sync,
            "hot_drop_enabled": settings.hot_drop_enabled,
            "focus_mode": settings.focus_mode,
            "smart_rules_count": settings.smart_rules.len(),
            "sync_pairs_count": settings.sync_pairs.len(),
            "config_profiles_count": settings.config_profiles.len(),
        },
        "incomplete_checkpoints_count": incomplete_count,
        "recent_sync_activity": sync_logs,
    });

    let json = serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())?;
    let target_path = match save_path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => state
            .engine
            .download_dir()
            .join(format!("ljruidrop-diagnostic-{}.json", ts)),
    };
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target_path, json.as_bytes()).map_err(|e| e.to_string())?;

    Ok(DiagnosticBundleReport {
        saved_path: target_path.to_string_lossy().to_string(),
        json,
    })
}

#[tauri::command]
pub async fn send_text_as_file(
    peer_id: String,
    file_name: String,
    content: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let base_name = Path::new(file_name.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("snippet.txt");
    let clean_name: String = base_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let final_name = if clean_name.trim_matches('.').is_empty() {
        "snippet.txt".to_string()
    } else {
        clean_name
    };
    let dir = std::env::temp_dir()
        .join("ljruidrop_snippets")
        .join(uuid::Uuid::new_v4().simple().to_string());
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file_path = dir.join(final_name);
    fs::write(&file_path, content.as_bytes()).map_err(|e| e.to_string())?;
    let res = state
        .engine
        .send_paths(&peer_id, vec![file_path.clone()])
        .await
        .map_err(|e| e.to_string());
    let _ = fs::remove_dir_all(&dir);
    res
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DiagnosticBundleReport {
    pub saved_path: String,
    pub json: String,
}

fn apply_and_save_settings(
    mut settings: AppSettings,
    app: &AppHandle,
    state: &AppState,
) -> Result<AppSettings, String> {
    let prev = state.settings.read().unwrap().clone();

    let dir = PathBuf::from(&settings.download_dir);
    state
        .engine
        .set_download_dir(dir)
        .map_err(|e| format!("Thư mục lưu không hợp lệ: {}", e))?;
    state.engine.set_auto_accept(settings.auto_accept);
    state
        .engine
        .set_max_bandwidth_mbps(settings.max_bandwidth_mbps);
    state
        .engine
        .set_organize_by_date(settings.organize_by_date);
    state.engine.set_smart_rules(settings.smart_rules.clone());

    if settings.hot_drop_dir.trim().is_empty() {
        settings.hot_drop_dir = PathBuf::from(&settings.download_dir)
            .join("HotDrop")
            .to_string_lossy()
            .to_string();
    }
    if settings.hot_drop_enabled {
        fs::create_dir_all(&settings.hot_drop_dir)
            .map_err(|e| format!("Không thể tạo thư mục Hot Drop: {}", e))?;
    }
    if settings.hot_drop_enabled != prev.hot_drop_enabled
        || settings.hot_drop_dir != prev.hot_drop_dir
    {
        state.hot_drop_tracker.lock().unwrap().reset();
    }

    if let Ok(exe_path) = std::env::current_exe() {
        state
            .platform
            .set_auto_start(settings.auto_start, &exe_path)
            .map_err(|e| e.to_string())?;
        state
            .platform
            .set_context_menu(settings.context_menu_enabled, &exe_path)
            .map_err(|e| e.to_string())?;
    }

    if settings.live_clipboard_sync && !prev.live_clipboard_sync {
        seed_clipboard_hash(state);
    }

    if settings.room_passphrase != prev.room_passphrase {
        let new_psk = derive_room_psk(&settings.room_passphrase);
        state.engine.set_psk(new_psk);
        let fp = network_psk_fingerprint(&new_psk);
        let _ = app.emit("ljruidrop://network-fingerprint-updated", fp);
    }

    if settings.strict_tofu != prev.strict_tofu {
        state
            .engine
            .set_auto_trust_psk_peers(!settings.strict_tofu);
    }

    state.save_settings(&settings)?;
    for pair in &settings.sync_pairs {
        if pair.enabled && !pair.local_dir.trim().is_empty() {
            let _ = fs::create_dir_all(&pair.local_dir);
        }
    }
    state.sync_runtime.set_pairs(settings.sync_pairs.clone());
    *state.settings.write().unwrap() = settings.clone();
    let _ = app.emit("ljruidrop://settings-updated", settings.clone());
    Ok(settings)
}

#[tauri::command]
pub fn update_settings(
    settings: AppSettings,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    apply_and_save_settings(settings, &app, &state)
}

#[tauri::command]
pub fn show_main_window_cmd(app: AppHandle) {
    show_main_window(&app);
}

#[tauri::command]
pub fn open_download_folder(
    path: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let target = path
        .map(PathBuf::from)
        .unwrap_or_else(|| state.engine.download_dir());
    let folder = if target.is_file() {
        target.parent().unwrap_or(&target).to_path_buf()
    } else {
        target
    };
    let _ = fs::create_dir_all(&folder);

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&folder)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&folder)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&folder)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err("Tệp không còn tồn tại trên ổ đĩa".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(p)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(p)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(p)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_image_thumbnail(path: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
        let p = Path::new(&path);
        if !p.is_file() {
            return Ok(None);
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => return Ok(None),
        };
        let meta = fs::metadata(p).map_err(|e| e.to_string())?;
        if meta.len() == 0 || meta.len() > MAX_THUMBNAIL_BYTES {
            return Ok(None);
        }
        let bytes = fs::read(p).map_err(|e| e.to_string())?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(Some(format!("data:{};base64,{}", mime, encoded)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn get_transfer_history(state: State<'_, AppState>) -> Vec<TransferHistoryItem> {
    state.history.read().unwrap().clone()
}

#[tauri::command]
pub fn clear_transfer_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<TransferHistoryItem>, String> {
    let empty = state.clear_history();
    let _ = app.emit("ljruidrop://history-updated", empty.clone());
    Ok(empty)
}

#[tauri::command]
pub async fn get_incomplete_transfers(
    state: State<'_, AppState>,
) -> Result<Vec<IncompleteTransferInfo>, String> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || engine.list_incomplete_transfers())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn discard_incomplete_transfer(
    checkpoint_path: String,
    state: State<'_, AppState>,
) -> Result<Vec<IncompleteTransferInfo>, String> {
    let engine = state.engine.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<IncompleteTransferInfo>, String> {
        engine
            .discard_incomplete_transfer(Path::new(&checkpoint_path))
            .map_err(|e| e.to_string())?;
        Ok(engine.list_incomplete_transfers())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn take_pending_send_paths(state: State<'_, AppState>) -> Vec<String> {
    let mut guard = state.pending_send_paths.lock().unwrap();
    std::mem::take(&mut *guard)
}

#[tauri::command]
pub fn get_local_ips() -> Vec<String> {
    list_local_lan_ips()
}

#[tauri::command]
pub async fn connect_direct_ip(ip: String, state: State<'_, AppState>) -> Result<PeerInfo, String> {
    state
        .engine
        .connect_direct_ip(&ip)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn rescan_peers(state: State<'_, AppState>) -> Result<(), String> {
    state.engine.trigger_rescan();
    Ok(())
}

#[tauri::command]
pub async fn get_firewall_status(state: State<'_, AppState>) -> Result<bool, String> {
    let platform = state.platform.clone();
    tokio::task::spawn_blocking(move || platform.check_firewall_ready())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ensure_firewall(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let platform = state.platform.clone();
    let ready = tokio::task::spawn_blocking(move || platform.ensure_firewall_rules())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let _ = app.emit("ljruidrop://firewall-status", ready);
    Ok(ready)
}

#[tauri::command]
pub async fn start_web_drop(
    shared_paths: Vec<String>,
    use_https: Option<bool>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WebDropSessionInfo, String> {
    let mut guard = state.web_drop.lock().await;
    if let Some(old) = guard.take() {
        old.shutdown();
    }

    let lan_ip = list_local_lan_ips()
        .into_iter()
        .next()
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let download_dir = state.engine.download_dir();
    let organize_by_date = state.engine.organize_by_date();

    let app_cb = app.clone();
    let on_uploaded = Arc::new(move |hist_item: TransferHistoryItem, notice| {
        if let Some(st) = app_cb.try_state::<AppState>() {
            let updated = st.push_history(hist_item.clone());
            let _ = app_cb.emit("ljruidrop://history-updated", updated);
        }
        send_desktop_notification(
            &app_cb,
            "Web Drop — Đã nhận tệp từ điện thoại",
            &hist_item.file_name,
            true,
        );
        let _ = app_cb.emit("ljruidrop://web-drop-received", notice);
    });

    let app_dev = app.clone();
    let on_devices_changed = Arc::new(move |devices: Vec<WebDropDeviceRequest>| {
        if devices.iter().any(|d| d.status == "pending") {
            send_desktop_notification(
                &app_dev,
                "Web Drop — Yêu cầu xác nhận thiết bị",
                "Có điện thoại vừa quét mã QR, hãy xác nhận trên PC.",
                true,
            );
        }
        let _ = app_dev.emit("ljruidrop://web-drop-devices", devices);
    });

    let app_exp = app.clone();
    let on_expired = Arc::new(move || {
        let _ = app_exp.emit("ljruidrop://web-drop-expired", true);
    });

    let app_clip = app.clone();
    let on_clipboard_from_mobile = Arc::new(move |text: String| {
        if let Some(st) = app_clip.try_state::<AppState>() {
            let bytes = text.as_bytes().to_vec();
            *st.last_clipboard_hash.lock().unwrap() =
                Some(clipboard_payload_hash("text/plain", &bytes));
            let updated_ring = st.clipboard_history.record(
                "received",
                Some("Web Drop (Clipboard)".to_string()),
                "text/plain".to_string(),
                bytes.clone(),
            );
            let _ = app_clip.emit("ljruidrop://clipboard-history-updated", updated_ring);

            let preview: String = text.chars().take(60).collect();
            let hist_item = TransferHistoryItem {
                id: uuid::Uuid::new_v4().to_string(),
                direction: TransferDirection::Receive,
                peer_name: "Web Drop (Clipboard)".to_string(),
                file_name: format!("Clipboard: {}", preview),
                file_count: 1,
                total_bytes: bytes.len() as u64,
                avg_speed_mbps: 0.0,
                verified_blake3: true,
                status: TransferStatus::Completed,
                timestamp: now_unix(),
                saved_paths: Vec::new(),
                is_clipboard: true,
                quick_text: Some(text.clone()),
            };
            let updated_hist = st.push_history(hist_item);
            let _ = app_clip.emit("ljruidrop://history-updated", updated_hist);
        }

        let text_for_os = text.clone();
        std::thread::spawn(move || {
            let _ = write_clipboard_payload("text/plain", text_for_os.as_bytes());
        });

        let preview_notif: String = text.chars().take(100).collect();
        send_desktop_notification(
            &app_clip,
            "Web Drop — Clipboard từ điện thoại",
            &preview_notif,
            true,
        );
        let _ = app_clip.emit("ljruidrop://web-drop-clipboard", text);
    });

    let initial_clipboard_text = tokio::task::spawn_blocking(|| {
        read_clipboard_payload()
            .ok()
            .filter(|(mime, _)| mime == "text/plain")
            .map(|(_, data)| String::from_utf8_lossy(&data).to_string())
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();

    let handle = start_web_drop_server(
        lan_ip,
        DEFAULT_WEB_DROP_PORT,
        use_https.unwrap_or(false),
        state.app_data_dir.clone(),
        download_dir,
        organize_by_date,
        shared_paths,
        initial_clipboard_text,
        WEB_DROP_TTL_SECS,
        on_uploaded,
        on_devices_changed,
        on_clipboard_from_mobile,
        on_expired,
    )
    .await?;

    let info = handle.info.clone();
    *guard = Some(handle);
    Ok(info)
}

#[tauri::command]
pub async fn stop_web_drop(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.web_drop.lock().await;
    if let Some(handle) = guard.take() {
        handle.shutdown();
    }
    Ok(())
}

#[tauri::command]
pub async fn add_web_drop_files(
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WebDropFile>, String> {
    let guard = state.web_drop.lock().await;
    let Some(handle) = guard.as_ref() else {
        return Err("Phiên Web Drop chưa được khởi động".to_string());
    };
    Ok(handle.add_files(paths))
}

#[tauri::command]
pub async fn get_web_drop_devices(
    state: State<'_, AppState>,
) -> Result<Vec<WebDropDeviceRequest>, String> {
    let guard = state.web_drop.lock().await;
    Ok(guard.as_ref().map(|h| h.list_devices()).unwrap_or_default())
}

#[tauri::command]
pub async fn respond_web_drop_device(
    device_key: String,
    approve: bool,
    state: State<'_, AppState>,
) -> Result<Vec<WebDropDeviceRequest>, String> {
    let guard = state.web_drop.lock().await;
    let Some(handle) = guard.as_ref() else {
        return Err("Phiên Web Drop chưa được khởi động".to_string());
    };
    Ok(handle.set_device_approval(&device_key, approve))
}

#[tauri::command]
pub async fn set_web_drop_clipboard(
    text: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let guard = state.web_drop.lock().await;
    let Some(handle) = guard.as_ref() else {
        return Err("Phiên Web Drop chưa được khởi động".to_string());
    };
    handle.set_clipboard_text(text);
    Ok(())
}

#[tauri::command]
pub async fn get_web_drop_clipboard(state: State<'_, AppState>) -> Result<String, String> {
    let guard = state.web_drop.lock().await;
    Ok(guard
        .as_ref()
        .map(|h| h.get_clipboard_text())
        .unwrap_or_default())
}

#[tauri::command]
pub fn get_web_drop_remembered_devices(
    state: State<'_, AppState>,
) -> Vec<WebDropRememberedDevice> {
    load_remembered_devices(&state.app_data_dir)
}

#[tauri::command]
pub fn revoke_web_drop_remembered_device(
    browser_id: String,
    state: State<'_, AppState>,
) -> Vec<WebDropRememberedDevice> {
    revoke_remembered_browser(&state.app_data_dir, &browser_id)
}

#[tauri::command]
pub async fn check_github_update() -> Result<GithubUpdateInfo, String> {
    check_latest_release(env!("CARGO_PKG_VERSION")).await
}

#[tauri::command]
pub async fn download_github_update(
    download_url: String,
    asset_name: Option<String>,
    expected_sha256: Option<String>,
    version: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppUpdateReadyPayload, String> {
    let app_prog = app.clone();
    let (staged_path, sha256) = download_and_verify_update(
        &download_url,
        asset_name.as_deref(),
        expected_sha256.as_deref(),
        env!("CARGO_PKG_VERSION"),
        &state.app_data_dir,
        move |prog| {
            let _ = app_prog.emit("ljruidrop://github-update-progress", prog);
        },
    )
    .await?;

    Ok(AppUpdateReadyPayload {
        peer_name: "GitHub Releases".to_string(),
        version,
        staged_path,
        sha256,
    })
}

#[tauri::command]
pub async fn push_self_update(
    peer_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let exe_path =
        std::env::current_exe().map_err(|e| format!("Không tìm thấy tệp chạy hiện tại: {}", e))?;
    let exe_c = exe_path.clone();
    let sha256 = tokio::task::spawn_blocking(move || sha256_file_hex(&exe_c))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Lỗi tính SHA-256: {}", e))?;

    let version = env!("CARGO_PKG_VERSION").to_string();
    state
        .engine
        .send_app_update(&peer_id, exe_path, version, sha256)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn apply_staged_update(
    staged_path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let staged = PathBuf::from(&staged_path);
    if !staged.is_file() {
        return Err("Tệp cập nhật tạm không tồn tại".to_string());
    }
    let file_name = staged
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let lower_name = file_name.to_ascii_lowercase();
    let is_valid_name = lower_name == "ljruidrop.update.exe"
        || lower_name.ends_with(".dmg")
        || lower_name.ends_with(".appimage")
        || lower_name.ends_with(".deb");
    if !is_valid_name {
        return Err("Đường dẫn tệp cập nhật không hợp lệ".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        if lower_name != "ljruidrop.update.exe" {
            return Err("Bản cập nhật Windows phải là ljruidrop.update.exe".to_string());
        }
        let current_exe =
            std::env::current_exe().map_err(|e| format!("Không tìm thấy current_exe: {}", e))?;

        if let Some(wd) = state.web_drop.lock().await.take() {
            wd.shutdown();
        }
        state.engine.shutdown();

        let pid = std::process::id();
        let script_path = std::env::temp_dir().join(format!("ljruidrop-updater-{}.ps1", pid));
        let staged_sq = staged.display().to_string().replace('\'', "''");
        let current_sq = current_exe.display().to_string().replace('\'', "''");

        let script = format!(
            concat!(
                "$TargetPid = {pid}\r\n",
                "$Staged = '{staged}'\r\n",
                "$Current = '{current}'\r\n",
                "Wait-Process -Id $TargetPid -Timeout 15 -ErrorAction SilentlyContinue\r\n",
                "for ($i = 0; $i -lt 30; $i++) {{\r\n",
                "  try {{\r\n",
                "    Copy-Item -LiteralPath $Staged -Destination $Current -Force -ErrorAction Stop\r\n",
                "    Remove-Item -LiteralPath $Staged -Force -ErrorAction SilentlyContinue\r\n",
                "    break\r\n",
                "  }} catch [System.UnauthorizedAccessException] {{\r\n",
                "    $sq = $Staged.Replace(\"'\", \"''\")\r\n",
                "    $cq = $Current.Replace(\"'\", \"''\")\r\n",
                "    $elevCmd = \"Copy-Item -LiteralPath '$sq' -Destination '$cq' -Force -ErrorAction Stop; Remove-Item -LiteralPath '$sq' -Force -ErrorAction SilentlyContinue\"\r\n",
                "    $bytes = [System.Text.Encoding]::Unicode.GetBytes($elevCmd)\r\n",
                "    $enc = [Convert]::ToBase64String($bytes)\r\n",
                "    try {{\r\n",
                "      Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -Wait -ArgumentList \"-NoProfile -ExecutionPolicy Bypass -EncodedCommand $enc\"\r\n",
                "    }} catch {{}}\r\n",
                "    break\r\n",
                "  }} catch {{\r\n",
                "    Start-Sleep -Milliseconds 300\r\n",
                "  }}\r\n",
                "}}\r\n",
                "Start-Sleep -Milliseconds 400\r\n",
                "Start-Process -FilePath $Current\r\n",
                "Remove-Item -LiteralPath $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue\r\n",
            ),
            pid = pid,
            staged = staged_sq,
            current = current_sq,
        );

        // Write UTF-8 with BOM so Windows PowerShell 5.1 reads non-ASCII user paths accurately.
        let mut script_bytes = Vec::with_capacity(3 + script.len());
        script_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        script_bytes.extend_from_slice(script.as_bytes());
        fs::write(&script_path, &script_bytes)
            .map_err(|e| format!("Không thể tạo script cập nhật: {}", e))?;

        let script_s = script_path.to_string_lossy().to_string();
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-File",
                &script_s,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Không thể khởi chạy tiến trình tự cập nhật: {}", e))?;
        app.exit(0);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = (app, state);
        std::process::Command::new("open")
            .arg(&staged)
            .spawn()
            .map_err(|e| format!("Không thể mở gói cài đặt macOS: {}", e))?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = (app, state);
        if lower_name.ends_with(".appimage") {
            let mut perms = fs::metadata(&staged)
                .map_err(|e| e.to_string())?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&staged, perms).map_err(|e| e.to_string())?;
        }
        let open_target = if lower_name.ends_with(".deb") {
            staged.as_path()
        } else {
            staged.parent().unwrap_or_else(|| Path::new("/"))
        };
        std::process::Command::new("xdg-open")
            .arg(open_target)
            .spawn()
            .map_err(|e| format!("Không thể mở thư mục/gói cập nhật Linux: {}", e))?;
        Ok(())
    }
}

#[tauri::command]
pub fn start_region_snip(app: AppHandle) {
    open_region_snipper(&app);
}

#[tauri::command]
pub fn get_pending_snip(state: State<'_, AppState>) -> Option<PendingSnipImage> {
    state.pending_snip.lock().unwrap().clone()
}

#[tauri::command]
pub async fn submit_region_snip(
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let raw_opt = state.pending_snip_rgba.lock().unwrap().take();
    *state.pending_snip.lock().unwrap() = None;
    if let Some(win) = app.get_webview_window("snipper") {
        let _ = win.close();
    }

    let Some((src_w, src_h, rgba)) = raw_opt else {
        return Err("Không còn ảnh chụp tạm trong bộ nhớ".to_string());
    };

    let png_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let png = crop_rgba_region(src_w, src_h, &rgba, x, y, width, height)?;
        let _ = write_clipboard_payload("image/png", &png);
        Ok(png)
    })
    .await
    .map_err(|e| e.to_string())??;

    let target_ids = state.resolve_target_peer_ids();
    if target_ids.is_empty() {
        *state.last_clipboard_hash.lock().unwrap() =
            Some(clipboard_payload_hash("image/png", &png_bytes));
        let updated_ring = state.clipboard_history.record(
            "local",
            None,
            "image/png".to_string(),
            png_bytes,
        );
        let _ = app.emit("ljruidrop://clipboard-history-updated", updated_ring);
        let _ = app.emit(
            "ljruidrop://hotkey-notice",
            serde_json::json!({
                "kind": "info",
                "text": "Đã cắt ảnh vào Clipboard (chưa chọn thiết bị online để gửi)."
            }),
        );
        return Ok(());
    }

    broadcast_clipboard_hotkey(
        &app,
        &state,
        &target_ids,
        "image/png".to_string(),
        png_bytes,
        "Ảnh cắt màn hình",
    )
    .await;
    Ok(())
}

#[tauri::command]
pub fn cancel_region_snip(app: AppHandle, state: State<'_, AppState>) {
    *state.pending_snip.lock().unwrap() = None;
    *state.pending_snip_rgba.lock().unwrap() = None;
    if let Some(win) = app.get_webview_window("snipper") {
        let _ = win.close();
    }
}

#[tauri::command]
pub async fn trigger_folder_sync_now(
    pair_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    Ok(state.sync_runtime.run_scan(pair_id.as_deref(), true).await)
}

#[tauri::command]
pub fn get_sync_activity_logs(state: State<'_, AppState>) -> Vec<SyncActivityLog> {
    state.sync_runtime.get_activity_logs()
}

#[tauri::command]
pub async fn run_lan_benchmark(
    peer_id: String,
    size_mb: Option<u64>,
    streams: Option<u8>,
    state: State<'_, AppState>,
) -> Result<LanBenchmarkReport, String> {
    let stream_count = streams.unwrap_or_else(|| state.engine.preferred_parallel_streams());
    state
        .engine
        .run_lan_benchmark(&peer_id, size_mb.unwrap_or(128), stream_count)
        .await
        .map_err(|e| e.to_string())
}
