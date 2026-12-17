mod commands;
mod github_update;
mod state;
mod sync_worker;
mod web_drop;

use base64::Engine as _;
use core_transfer::engine::{EngineConfig, TransferDirection, TransferEngine, TransferEvent};
use platform_bridge::PlatformProvider;
use serde::Serialize;
use state::{
    clipboard_payload_hash, encode_rgba_to_png, match_smart_rule, new_platform,
    read_clipboard_payload, write_clipboard_payload, AppState, ClipboardRingBuffer, HotDropTracker,
    PendingSnipImage,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;

const MAX_LIVE_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024; // 8 MB cap for automatic live sync

#[derive(Debug, Clone, Serialize)]
struct ClipboardNotice {
    transfer_id: String,
    peer_id: String,
    peer_name: String,
    mime: String,
    preview: String,
    byte_len: usize,
    full_text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct QuickTextNotice {
    transfer_id: String,
    peer_id: String,
    peer_name: String,
    text: String,
    timestamp: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppUpdateReadyPayload {
    pub peer_name: String,
    pub version: String,
    pub staged_path: String,
    pub sha256: String,
}

fn parse_send_args(args: &[String]) -> Vec<String> {
    let mut paths = Vec::new();
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--send" {
            if let Some(p) = iter.next() {
                paths.push(p.clone());
            }
        }
    }
    paths
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

pub fn toggle_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(false);
        let minimized = win.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = win.hide();
        } else {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
        }
    }
}

pub fn send_desktop_notification(
    app: &AppHandle,
    title: &str,
    body: &str,
    only_when_hidden: bool,
) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    {
        let s = state.settings.read().unwrap();
        if s.focus_mode || !s.desktop_notifications {
            return;
        }
    }
    if only_when_hidden {
        if let Some(win) = app.get_webview_window("main") {
            let visible = win.is_visible().unwrap_or(false);
            let focused = win.is_focused().unwrap_or(false);
            if visible && focused {
                return;
            }
        }
    }
    let _ = app.notification().builder().title(title).body(body).show();
}

pub fn seed_clipboard_hash(state: &AppState) {
    let hash_ref = state.last_clipboard_hash.clone();
    std::thread::spawn(move || {
        if let Ok((mime, data)) = read_clipboard_payload() {
            let h = clipboard_payload_hash(&mime, &data);
            *hash_ref.lock().unwrap() = Some(h);
        }
    });
}

pub(crate) async fn broadcast_clipboard_hotkey(
    handle: &AppHandle,
    state: &AppState,
    target_ids: &[String],
    mime: String,
    data: Vec<u8>,
    label: &str,
) {
    *state.last_clipboard_hash.lock().unwrap() = Some(clipboard_payload_hash(&mime, &data));

    let peers = state.engine.list_peers();
    let target_names: Vec<String> = target_ids
        .iter()
        .map(|id| {
            peers
                .iter()
                .find(|p| p.device_id == *id)
                .map(|p| p.device_name.clone())
                .unwrap_or_else(|| "Peer".to_string())
        })
        .collect();
    let target_summary = if target_names.len() == 1 {
        target_names[0].clone()
    } else {
        format!("{} máy", target_names.len())
    };

    let updated_ring = state.clipboard_history.record(
        "sent",
        Some(target_summary.clone()),
        mime.clone(),
        data.clone(),
    );
    let _ = handle.emit("ljruidrop://clipboard-history-updated", updated_ring);

    let mut join_set = tokio::task::JoinSet::new();
    for peer_id in target_ids {
        let eng = state.engine.clone();
        let pid = peer_id.clone();
        let m = mime.clone();
        let d = data.clone();
        join_set.spawn(async move { eng.send_clipboard(&pid, m, d).await });
    }

    let mut ok_count = 0usize;
    let mut last_err: Option<String> = None;
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok(_)) => ok_count += 1,
            Ok(Err(err)) => last_err = Some(err.to_string()),
            Err(err) => last_err = Some(err.to_string()),
        }
    }

    if ok_count > 0 {
        let msg = format!("Đã gửi {} tới {}", label, target_summary);
        send_desktop_notification(handle, &format!("LjruiDrop — Đã gửi {}", label), &msg, false);
        let _ = handle.emit(
            "ljruidrop://hotkey-notice",
            serde_json::json!({ "kind": "info", "text": msg }),
        );
    } else if let Some(err) = last_err {
        let msg = format!("Gửi {} thất bại: {}", label, err);
        send_desktop_notification(handle, "LjruiDrop — Lỗi phím tắt", &msg, false);
        let _ = handle.emit(
            "ljruidrop://hotkey-notice",
            serde_json::json!({ "kind": "error", "text": msg }),
        );
    }
}

pub fn open_region_snipper(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = handle.try_state::<AppState>() else {
            return;
        };
        let platform = state.platform.clone();
        let cap = tokio::task::spawn_blocking(move || -> Result<(u32, u32, Vec<u8>, String), String> {
            let (w, h, rgba) = platform
                .capture_primary_screen_rgba()
                .map_err(|e| e.to_string())?;
            let png_bytes = encode_rgba_to_png(w, h, &rgba)?;
            let png_base64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
            Ok((w, h, rgba, png_base64))
        })
        .await;

        let (w, h, rgba, png_base64) = match cap {
            Ok(Ok(data)) => data,
            Ok(Err(err)) => {
                send_desktop_notification(&handle, "LjruiDrop (Ctrl+Shift+S)", &err, false);
                let _ = handle.emit(
                    "ljruidrop://hotkey-notice",
                    serde_json::json!({ "kind": "error", "text": err }),
                );
                return;
            }
            Err(_) => return,
        };

        *state.pending_snip_rgba.lock().unwrap() = Some((w, h, rgba));
        *state.pending_snip.lock().unwrap() = Some(PendingSnipImage {
            width: w,
            height: h,
            png_base64,
        });

        if let Some(win) = handle.get_webview_window("snipper") {
            let _ = win.show();
            let _ = win.set_focus();
            let _ = handle.emit("ljruidrop://snipper-ready", ());
        } else if let Err(err) = WebviewWindowBuilder::new(
            &handle,
            "snipper",
            WebviewUrl::App("index.html?mode=snipper".into()),
        )
        .title("LjruiDrop Region Snipper")
        .fullscreen(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .build()
        {
            tracing::warn!("Could not open snipper window: {}", err);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init();

    let startup_args: Vec<String> = std::env::args().collect();
    let start_minimized = startup_args.iter().any(|a| a == "--minimized");
    let initial_send_paths = parse_send_args(&startup_args);

    let shortcut_send_clip = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyD);
    let shortcut_toggle_win =
        Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyL);
    let shortcut_screenshot =
        Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyS);

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    if shortcut == &shortcut_toggle_win {
                        toggle_main_window(app);
                    } else if shortcut == &shortcut_send_clip {
                        let handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let Some(state) = handle.try_state::<AppState>() else {
                                return;
                            };
                            let target_ids = state.resolve_target_peer_ids();
                            if target_ids.is_empty() {
                                send_desktop_notification(
                                    &handle,
                                    "LjruiDrop (Ctrl+Shift+D)",
                                    "Không có thiết bị nào đang trực tuyến trong LAN.",
                                    false,
                                );
                                let _ = handle.emit(
                                    "ljruidrop://hotkey-notice",
                                    serde_json::json!({
                                        "kind": "error",
                                        "text": "Ctrl+Shift+D: Không có thiết bị nào đang trực tuyến."
                                    }),
                                );
                                return;
                            }

                            let read_res =
                                tokio::task::spawn_blocking(read_clipboard_payload).await;
                            let (mime, data) = match read_res {
                                Ok(Ok(pair)) => pair,
                                Ok(Err(msg)) => {
                                    send_desktop_notification(
                                        &handle,
                                        "LjruiDrop (Ctrl+Shift+D)",
                                        &msg,
                                        false,
                                    );
                                    return;
                                }
                                Err(_) => return,
                            };

                            broadcast_clipboard_hotkey(&handle, &state, &target_ids, mime, data, "Clipboard").await;
                        });
                    } else if shortcut == &shortcut_screenshot {
                        open_region_snipper(app);
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let paths = parse_send_args(&argv);
            if !paths.is_empty() {
                if let Some(state) = app.try_state::<AppState>() {
                    state
                        .pending_send_paths
                        .lock()
                        .unwrap()
                        .extend(paths.clone());
                }
                let _ = app.emit("ljruidrop://context-send", paths);
            }
            show_main_window(app);
        }))
        .setup(move |app| {
            let platform = new_platform();
            let app_data_dir = platform.get_app_data_dir();
            let settings = AppState::load_settings(&platform, &app_data_dir);
            let history = AppState::load_history(&app_data_dir);

            let mut cfg = EngineConfig::new(
                platform.get_device_name(),
                app_data_dir.clone(),
                PathBuf::from(&settings.download_dir),
            );
            cfg.psk = core_crypto::derive_room_psk(&settings.room_passphrase);
            cfg.auto_trust_psk_peers = !settings.strict_tofu;
            cfg.auto_accept = settings.auto_accept;
            cfg.max_bandwidth_mbps = settings.max_bandwidth_mbps;
            cfg.organize_by_date = settings.organize_by_date;

            let engine = tauri::async_runtime::block_on(TransferEngine::start(cfg))
                .expect("failed to start LjruiDrop transfer engine");
            engine.set_smart_rules(settings.smart_rules.clone());

            if settings.hot_drop_enabled && !settings.hot_drop_dir.trim().is_empty() {
                let _ = std::fs::create_dir_all(&settings.hot_drop_dir);
            }

            let sync_runtime = Arc::new(sync_worker::SyncRuntime::new(
                settings.sync_pairs.clone(),
                engine.clone(),
                platform.clone(),
            ));
            let sync_emit_handle = app.handle().clone();
            sync_runtime.set_on_activity(Arc::new(move |logs| {
                let _ = sync_emit_handle.emit("ljruidrop://sync-activity-updated", logs);
            }));
            engine.set_sync_handler(sync_runtime.clone());

            let app_state = AppState {
                platform,
                app_data_dir,
                engine: engine.clone(),
                settings: RwLock::new(settings.clone()),
                history: RwLock::new(history),
                clipboard_history: ClipboardRingBuffer::new(),
                hot_drop_tracker: Mutex::new(HotDropTracker::default()),
                pending_send_paths: Mutex::new(initial_send_paths),
                last_clipboard_hash: Arc::new(Mutex::new(None)),
                selected_peer_id: RwLock::new(None),
                selected_target_ids: RwLock::new(Vec::new()),
                web_drop: tokio::sync::Mutex::new(None),
                pending_snip: Mutex::new(None),
                pending_snip_rgba: Mutex::new(None),
                sync_runtime: sync_runtime.clone(),
            };
            if settings.live_clipboard_sync {
                seed_clipboard_hash(&app_state);
            }
            app.manage(app_state);

            // Register global hotkeys best-effort (never crash if occupied by another app)
            for sc in [shortcut_send_clip, shortcut_toggle_win, shortcut_screenshot] {
                if let Err(err) = app.global_shortcut().register(sc) {
                    tracing::warn!("Could not register global shortcut {:?}: {}", sc, err);
                }
            }

            // System Tray with quick toggles (no floating bubble)
            let open_item = MenuItem::with_id(app, "open", "Mở LjruiDrop", true, None::<&str>)?;
            let auto_accept_item = CheckMenuItem::with_id(
                app,
                "toggle_auto_accept",
                "Tự động nhận (Auto-Accept)",
                true,
                settings.auto_accept,
                None::<&str>,
            )?;
            let live_clip_item = CheckMenuItem::with_id(
                app,
                "toggle_live_clipboard",
                "Đồng bộ Clipboard 2 chiều",
                true,
                settings.live_clipboard_sync,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(app, "quit", "Thoát hoàn toàn", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&open_item, &auto_accept_item, &live_clip_item, &quit_item],
            )?;

            let mut tray_builder = TrayIconBuilder::new()
                .tooltip("LjruiDrop — Encrypted LAN Transfer")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => show_main_window(app),
                    "toggle_auto_accept" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            let next = !state.engine.is_auto_accept();
                            state.engine.set_auto_accept(next);
                            let updated = {
                                let mut s = state.settings.write().unwrap();
                                s.auto_accept = next;
                                s.clone()
                            };
                            let _ = state.save_settings(&updated);
                            let _ = app.emit("ljruidrop://settings-updated", updated);
                        }
                    }
                    "toggle_live_clipboard" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            let updated = {
                                let mut s = state.settings.write().unwrap();
                                s.live_clipboard_sync = !s.live_clipboard_sync;
                                s.clone()
                            };
                            if updated.live_clipboard_sync {
                                seed_clipboard_hash(&state);
                            }
                            let _ = state.save_settings(&updated);
                            let _ = app.emit("ljruidrop://settings-updated", updated);
                        }
                    }
                    "quit" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            if let Ok(mut wd) = state.web_drop.try_lock() {
                                if let Some(h) = wd.take() {
                                    h.shutdown();
                                }
                            }
                            state.engine.shutdown();
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder.build(app)?;

            if start_minimized {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Auto-configure Windows Firewall + adapt parallel streams to LAN link speed in background
            let fw_handle = app.handle().clone();
            let eng_adapt = engine.clone();
            std::thread::spawn(move || {
                let plat = new_platform();
                let ready = plat.ensure_firewall_rules().unwrap_or(false);
                let _ = fw_handle.emit("ljruidrop://firewall-status", ready);
                if let Some(link) = plat.get_lan_link_info() {
                    eng_adapt.adapt_parallel_streams_from_link(link.link_speed_mbps, link.is_wifi);
                }
            });

            // Live 2-way Clipboard Sync + RAM 20-item ring buffer watcher (600ms interval)
            let clip_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(600));
                loop {
                    ticker.tick().await;
                    let Some(state) = clip_handle.try_state::<AppState>() else {
                        continue;
                    };
                    let live_sync = state.settings.read().unwrap().live_clipboard_sync;

                    let Ok(Ok((mime, data))) =
                        tokio::task::spawn_blocking(read_clipboard_payload).await
                    else {
                        continue;
                    };
                    if data.is_empty() || data.len() > MAX_LIVE_CLIPBOARD_BYTES {
                        continue;
                    }

                    let hash = clipboard_payload_hash(&mime, &data);
                    let changed = {
                        let mut guard = state.last_clipboard_hash.lock().unwrap();
                        match *guard {
                            None => {
                                *guard = Some(hash);
                                false
                            }
                            Some(prev) if prev == hash => false,
                            Some(_) => {
                                *guard = Some(hash);
                                true
                            }
                        }
                    };

                    if !changed {
                        continue;
                    }

                    // Always record local clipboard snapshots into the RAM-only 20-item ring buffer
                    let updated_ring = state.clipboard_history.record(
                        if live_sync { "sent" } else { "local" },
                        None,
                        mime.clone(),
                        data.clone(),
                    );
                    let _ = clip_handle.emit("ljruidrop://clipboard-history-updated", updated_ring);

                    if !live_sync {
                        continue;
                    }

                    let mut targets: Vec<String> = state
                        .engine
                        .list_peers()
                        .into_iter()
                        .filter(|p| p.online && p.is_trusted)
                        .map(|p| p.device_id)
                        .collect();
                    if let Some(selected) = state.selected_peer_id.read().unwrap().clone() {
                        if let Some(pos) = targets.iter().position(|id| id == &selected) {
                            targets.swap(0, pos);
                        }
                    }

                    for peer_id in targets {
                        let eng = state.engine.clone();
                        let mime_c = mime.clone();
                        let data_c = data.clone();
                        tokio::spawn(async move {
                            if let Err(err) = eng.send_clipboard(&peer_id, mime_c, data_c).await {
                                tracing::debug!(
                                    "Live clipboard sync to {} skipped: {}",
                                    peer_id,
                                    err
                                );
                            }
                        });
                    }
                }
            });

            // Hot Drop Folder Watcher (1500ms stability-gated polling)
            let hotdrop_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(1500));
                loop {
                    ticker.tick().await;
                    let Some(state) = hotdrop_handle.try_state::<AppState>() else {
                        continue;
                    };
                    let (enabled, dir_str, rules) = {
                        let s = state.settings.read().unwrap();
                        (s.hot_drop_enabled, s.hot_drop_dir.clone(), s.smart_rules.clone())
                    };
                    if !enabled || dir_str.trim().is_empty() {
                        continue;
                    }
                    let dir = PathBuf::from(&dir_str);
                    let raw_ready = {
                        let mut tracker = state.hot_drop_tracker.lock().unwrap();
                        tracker.poll_ready_files(&dir)
                    };
                    if raw_ready.is_empty() {
                        continue;
                    }

                    // Apply Smart Rules before pushing Hot Drop files
                    let mut ready_files = Vec::new();
                    for path in raw_ready {
                        let fname = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("");
                        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        if let Some(rule) = match_smart_rule(&rules, fname, size) {
                            if rule.action == "skip" {
                                continue;
                            }
                            if rule.action == "auto_copy_text" && size <= 1024 * 1024 {
                                if let Ok(bytes) = std::fs::read(&path) {
                                    if std::str::from_utf8(&bytes).is_ok() {
                                        *state.last_clipboard_hash.lock().unwrap() =
                                            Some(clipboard_payload_hash("text/plain", &bytes));
                                        let updated_ring = state.clipboard_history.record(
                                            "local",
                                            Some(format!("Hot Drop ({})", fname)),
                                            "text/plain".to_string(),
                                            bytes.clone(),
                                        );
                                        let _ = hotdrop_handle.emit(
                                            "ljruidrop://clipboard-history-updated",
                                            updated_ring,
                                        );
                                        let _ = tokio::task::spawn_blocking(move || {
                                            let _ = write_clipboard_payload("text/plain", &bytes);
                                        })
                                        .await;
                                    }
                                }
                            }
                        }
                        ready_files.push(path);
                    }
                    if ready_files.is_empty() {
                        continue;
                    }

                    let Some(target_id) = state.resolve_target_peer_id() else {
                        let _ = hotdrop_handle.emit(
                            "ljruidrop://hotkey-notice",
                            serde_json::json!({
                                "kind": "error",
                                "text": "Hot Drop: phát hiện tệp mới nhưng chưa có thiết bị nào trực tuyến."
                            }),
                        );
                        continue;
                    };

                    let peer_name = state
                        .engine
                        .list_peers()
                        .into_iter()
                        .find(|p| p.device_id == target_id)
                        .map(|p| p.device_name)
                        .unwrap_or_else(|| "Peer".to_string());

                    let file_label = if ready_files.len() == 1 {
                        ready_files[0]
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("file")
                            .to_string()
                    } else {
                        format!("{} tệp", ready_files.len())
                    };

                    let eng = state.engine.clone();
                    let h = hotdrop_handle.clone();
                    tokio::spawn(async move {
                        match eng.send_paths(&target_id, ready_files).await {
                            Ok(_) => {
                                let msg = format!("Hot Drop: Đang gửi {} tới {}", file_label, peer_name);
                                send_desktop_notification(&h, "LjruiDrop Hot Drop", &msg, true);
                                let _ = h.emit(
                                    "ljruidrop://hotkey-notice",
                                    serde_json::json!({ "kind": "info", "text": msg }),
                                );
                            }
                            Err(err) => {
                                let msg = format!("Hot Drop gửi thất bại: {}", err);
                                let _ = h.emit(
                                    "ljruidrop://hotkey-notice",
                                    serde_json::json!({ "kind": "error", "text": msg }),
                                );
                            }
                        }
                    });
                }
            });

            // Live Folder Sync background scanner (3s interval)
            let sync_rt = sync_runtime;
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(3));
                loop {
                    ticker.tick().await;
                    let _ = sync_rt.run_scan(None, false).await;
                }
            });

            // Quiet periodic background update check every 6 hours (badge-only, no modal popup)
            let upd_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(6 * 3600));
                ticker.tick().await; // skip immediate tick (frontend checks once on mount)
                loop {
                    ticker.tick().await;
                    if let Ok(info) =
                        github_update::check_latest_release(env!("CARGO_PKG_VERSION")).await
                    {
                        if info.has_update {
                            let _ = upd_handle.emit("ljruidrop://github-update-available", info);
                        }
                    }
                }
            });

            // Bridge core-transfer events to the Tauri frontend + system clipboard + native toast
            let handle = app.handle().clone();
            let mut rx = engine.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    match ev {
                        TransferEvent::PeersUpdated(peers) => {
                            let _ = handle.emit("ljruidrop://peers", peers);
                        }
                        TransferEvent::SecurityShieldUpdated(stats) => {
                            let _ = handle.emit("ljruidrop://security-shield", stats);
                        }
                        TransferEvent::PairingPinDisplay {
                            peer_id,
                            peer_name,
                            pin,
                        } => {
                            show_main_window(&handle);
                            let _ = handle.emit(
                                "ljruidrop://pairing-pin-display",
                                serde_json::json!({
                                    "peer_id": peer_id,
                                    "peer_name": peer_name,
                                    "pin": pin
                                }),
                            );
                        }
                        TransferEvent::PairingPinRequired { peer_id, peer_name } => {
                            let _ = handle.emit(
                                "ljruidrop://pairing-pin-required",
                                serde_json::json!({
                                    "peer_id": peer_id,
                                    "peer_name": peer_name
                                }),
                            );
                        }
                        TransferEvent::PeerPaired { peer_id, peer_name } => {
                            let _ = handle.emit(
                                "ljruidrop://peer-paired",
                                serde_json::json!({
                                    "peer_id": peer_id,
                                    "peer_name": peer_name
                                }),
                            );
                        }
                        TransferEvent::IncomingOffer(offer) => {
                            let is_focus = handle
                                .try_state::<AppState>()
                                .map(|st| st.settings.read().unwrap().focus_mode)
                                .unwrap_or(false);
                            if !is_focus {
                                show_main_window(&handle);
                            }
                            let _ = handle.emit("ljruidrop://incoming-offer", offer);
                        }
                        TransferEvent::TransferProgress(prog) => {
                            let _ = handle.emit("ljruidrop://transfer-progress", prog);
                        }
                        TransferEvent::ClipboardReceived {
                            transfer_id,
                            peer_id,
                            peer_name,
                            mime,
                            data,
                        } => {
                            let full_text = if !mime.starts_with("image/") && data.len() <= 64 * 1024 {
                                Some(String::from_utf8_lossy(&data).to_string())
                            } else {
                                None
                            };
                            let preview = if mime.starts_with("image/") {
                                format!("Ảnh PNG ({} KB)", data.len().div_ceil(1024))
                            } else {
                                let txt = String::from_utf8_lossy(&data);
                                txt.chars().take(120).collect::<String>()
                            };
                            let byte_len = data.len();

                            // Record hash & store in RAM-only 20-item clipboard ring buffer BEFORE OS write
                            if let Some(state) = handle.try_state::<AppState>() {
                                *state.last_clipboard_hash.lock().unwrap() =
                                    Some(clipboard_payload_hash(&mime, &data));
                                let updated_ring = state.clipboard_history.record(
                                    "received",
                                    Some(peer_name.clone()),
                                    mime.clone(),
                                    data.clone(),
                                );
                                let _ = handle
                                    .emit("ljruidrop://clipboard-history-updated", updated_ring);
                            }

                            let mime_c = mime.clone();
                            let _ = tokio::task::spawn_blocking(move || {
                                if let Err(err) = write_clipboard_payload(&mime_c, &data) {
                                    tracing::warn!("Failed writing received clipboard: {}", err);
                                }
                            })
                            .await;

                            send_desktop_notification(
                                &handle,
                                &format!("Clipboard từ {}", peer_name),
                                &preview,
                                true,
                            );

                            let _ = handle.emit(
                                "ljruidrop://clipboard-received",
                                ClipboardNotice {
                                    transfer_id,
                                    peer_id,
                                    peer_name,
                                    mime,
                                    preview,
                                    byte_len,
                                    full_text,
                                },
                            );
                        }
                        TransferEvent::QuickTextReceived {
                            transfer_id,
                            peer_id,
                            peer_name,
                            text,
                            timestamp,
                        } => {
                            let preview: String = text.chars().take(120).collect();
                            send_desktop_notification(
                                &handle,
                                &format!("Ghi chú mới từ {}", peer_name),
                                &preview,
                                true,
                            );
                            let _ = handle.emit(
                                "ljruidrop://quick-text-received",
                                QuickTextNotice {
                                    transfer_id,
                                    peer_id,
                                    peer_name,
                                    text,
                                    timestamp,
                                },
                            );
                        }
                        TransferEvent::AppUpdateReady {
                            peer_name,
                            version,
                            staged_path,
                            sha256,
                        } => {
                            show_main_window(&handle);
                            send_desktop_notification(
                                &handle,
                                "Bản cập nhật LjruiDrop sẵn sàng",
                                &format!(
                                    "Nhận bản v{} từ {} (đã xác thực SHA-256)",
                                    version, peer_name
                                ),
                                false,
                            );
                            let _ = handle.emit(
                                "ljruidrop://app-update-ready",
                                AppUpdateReadyPayload {
                                    peer_name,
                                    version,
                                    staged_path,
                                    sha256,
                                },
                            );
                        }
                        TransferEvent::SyncFileReceived {
                            pair_id,
                            peer_id,
                            rel_path,
                            saved_path,
                            delta_saved_bytes,
                        } => {
                            let _ = handle.emit(
                                "ljruidrop://sync-file-received",
                                serde_json::json!({
                                    "pair_id": pair_id,
                                    "peer_id": peer_id,
                                    "rel_path": rel_path,
                                    "saved_path": saved_path,
                                    "delta_saved_bytes": delta_saved_bytes,
                                }),
                            );
                        }
                        TransferEvent::SmartRuleAutoCopy { file_name, text } => {
                            let bytes = text.into_bytes();
                            if let Some(state) = handle.try_state::<AppState>() {
                                *state.last_clipboard_hash.lock().unwrap() =
                                    Some(clipboard_payload_hash("text/plain", &bytes));
                                let updated_ring = state.clipboard_history.record(
                                    "received",
                                    Some(format!("Smart Rule ({})", file_name)),
                                    "text/plain".to_string(),
                                    bytes.clone(),
                                );
                                let _ = handle
                                    .emit("ljruidrop://clipboard-history-updated", updated_ring);
                            }
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = write_clipboard_payload("text/plain", &bytes);
                            })
                            .await;
                            let _ = handle.emit(
                                "ljruidrop://hotkey-notice",
                                serde_json::json!({
                                    "kind": "info",
                                    "text": format!("Smart Rule: Đã tự động chép nội dung {} vào Clipboard", file_name)
                                }),
                            );
                        }
                        TransferEvent::TransferHistoryRecorded(item) => {
                            let notify_body = if item.direction == TransferDirection::Receive
                                && !item.is_clipboard
                            {
                                Some((
                                    format!("Đã nhận xong từ {}", item.peer_name),
                                    item.file_name.clone(),
                                ))
                            } else {
                                None
                            };
                            if let Some(state) = handle.try_state::<AppState>() {
                                let updated = state.push_history(item);
                                let _ = handle.emit("ljruidrop://history-updated", updated);
                            }
                            if let Some((title, body)) = notify_body {
                                send_desktop_notification(&handle, &title, &body, true);
                            }
                        }
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_license_status,
            commands::get_hwid,
            commands::get_device_info,
            commands::get_security_shield_stats,
            commands::get_lan_link_info,
            commands::import_license,
            commands::get_peers,
            commands::request_pairing,
            commands::confirm_pairing,
            commands::send_paths,
            commands::send_clipboard,
            commands::get_clipboard_history,
            commands::restore_clipboard_history_item,
            commands::resend_clipboard_history_item,
            commands::clear_clipboard_history,
            commands::send_quick_text,
            commands::open_external_url,
            commands::respond_to_offer,
            commands::pause_transfer,
            commands::resume_transfer,
            commands::cancel_transfer,
            commands::get_settings,
            commands::update_settings,
            commands::show_main_window_cmd,
            commands::set_selected_peer,
            commands::set_selected_peers,
            commands::get_trusted_peers,
            commands::trust_peer_direct,
            commands::remove_trusted_peer,
            commands::update_trusted_peer_rules,
            commands::open_download_folder,
            commands::open_file,
            commands::get_image_thumbnail,
            commands::get_transfer_history,
            commands::clear_transfer_history,
            commands::get_incomplete_transfers,
            commands::discard_incomplete_transfer,
            commands::take_pending_send_paths,
            commands::get_local_ips,
            commands::connect_direct_ip,
            commands::rescan_peers,
            commands::get_firewall_status,
            commands::ensure_firewall,
            commands::start_web_drop,
            commands::stop_web_drop,
            commands::add_web_drop_files,
            commands::get_web_drop_devices,
            commands::respond_web_drop_device,
            commands::set_web_drop_clipboard,
            commands::get_web_drop_clipboard,
            commands::get_web_drop_remembered_devices,
            commands::revoke_web_drop_remembered_device,
            commands::check_github_update,
            commands::download_github_update,
            commands::push_self_update,
            commands::apply_staged_update,
            commands::get_app_version,
            commands::start_region_snip,
            commands::get_pending_snip,
            commands::submit_region_snip,
            commands::cancel_region_snip,
            commands::trigger_folder_sync_now,
            commands::get_sync_activity_logs,
            commands::get_adaptive_streams,
            commands::run_lan_benchmark,
            commands::apply_config_profile,
            commands::export_diagnostic_bundle,
            commands::send_text_as_file,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LjruiDrop");
}
