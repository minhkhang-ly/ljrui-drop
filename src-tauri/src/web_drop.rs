use core_transfer::discovery::now_unix;
use core_transfer::engine::{
    today_date_folder, TransferDirection, TransferHistoryItem, TransferStatus,
};
use core_transfer::sanitize::{sanitize_relative_path, unique_dest_path};
use qrcode::render::svg;
use qrcode::QrCode;
use rand::RngCore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::fs::File as AsyncFile;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

pub const DEFAULT_WEB_DROP_PORT: u16 = 47823;
/// Anti-hijack hard session lifetime: 10 minutes.
pub const WEB_DROP_TTL_SECS: u64 = 600;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const STREAM_BUF_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDropFile {
    pub index: usize,
    pub name: String,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDropDeviceRequest {
    pub device_key: String,
    pub ip: String,
    pub device_label: String,
    pub user_agent: String,
    /// One of `"pending"`, `"approved"`, `"denied"`.
    pub status: String,
    pub requested_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDropSessionInfo {
    pub url: String,
    pub port: u16,
    pub token: String,
    pub qr_svg: String,
    pub files: Vec<WebDropFile>,
    pub expires_at: u64,
    pub ttl_secs: u64,
    #[serde(default)]
    pub is_https: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDropRememberedDevice {
    pub browser_id: String,
    pub device_label: String,
    pub user_agent: String,
    pub approved_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDropReceivedNotice {
    pub file_name: String,
    pub saved_path: String,
    pub size: u64,
    pub timestamp: u64,
}

pub type OnFileUploaded = Arc<dyn Fn(TransferHistoryItem, WebDropReceivedNotice) + Send + Sync>;
pub type OnDevicesChanged = Arc<dyn Fn(Vec<WebDropDeviceRequest>) + Send + Sync>;
pub type OnClipboardFromMobile = Arc<dyn Fn(String) + Send + Sync>;
pub type OnSessionExpired = Arc<dyn Fn() + Send + Sync>;

const WEB_DROP_TRUSTED_FILE: &str = "web_drop_trusted.json";
const REMEMBER_TTL_SECS: u64 = 86_400; // 24h
const MOBILE_ICON_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");

fn valid_browser_id(id: &str) -> bool {
    let t = id.trim();
    !t.is_empty()
        && t.len() <= 128
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn load_remembered_devices(app_data_dir: &Path) -> Vec<WebDropRememberedDevice> {
    let path = app_data_dir.join(WEB_DROP_TRUSTED_FILE);
    let now = now_unix();
    let mut list: Vec<WebDropRememberedDevice> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<WebDropRememberedDevice>>(&s).ok())
        .unwrap_or_default();
    let before = list.len();
    list.retain(|d| now < d.expires_at && valid_browser_id(&d.browser_id));
    if list.len() != before {
        save_remembered_devices(app_data_dir, &list);
    }
    list.sort_by(|a, b| b.approved_at.cmp(&a.approved_at));
    list
}

fn save_remembered_devices(app_data_dir: &Path, list: &[WebDropRememberedDevice]) {
    let path = app_data_dir.join(WEB_DROP_TRUSTED_FILE);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(list) {
        let _ = fs::write(&path, json);
    }
}

pub fn remember_browser_device(
    app_data_dir: &Path,
    browser_id: &str,
    device_label: &str,
    user_agent: &str,
) -> Option<WebDropRememberedDevice> {
    let bid = browser_id.trim();
    if !valid_browser_id(bid) {
        return None;
    }
    let now = now_unix();
    let entry = WebDropRememberedDevice {
        browser_id: bid.to_string(),
        device_label: device_label.to_string(),
        user_agent: user_agent.chars().take(160).collect(),
        approved_at: now,
        expires_at: now.saturating_add(REMEMBER_TTL_SECS),
    };
    let mut list = load_remembered_devices(app_data_dir);
    list.retain(|d| d.browser_id != bid);
    list.insert(0, entry.clone());
    save_remembered_devices(app_data_dir, &list);
    Some(entry)
}

pub fn revoke_remembered_browser(
    app_data_dir: &Path,
    browser_id: &str,
) -> Vec<WebDropRememberedDevice> {
    let mut list = load_remembered_devices(app_data_dir);
    list.retain(|d| d.browser_id != browser_id);
    save_remembered_devices(app_data_dir, &list);
    list
}

pub fn is_browser_remembered(app_data_dir: &Path, browser_id: &str) -> bool {
    let bid = browser_id.trim();
    if !valid_browser_id(bid) {
        return false;
    }
    let now = now_unix();
    load_remembered_devices(app_data_dir)
        .iter()
        .any(|d| d.browser_id == bid && now < d.expires_at)
}

pub struct WebDropHandle {
    pub info: WebDropSessionInfo,
    shared_files: Arc<RwLock<Vec<WebDropFile>>>,
    devices: Arc<RwLock<HashMap<String, WebDropDeviceRequest>>>,
    shared_clipboard_text: Arc<RwLock<String>>,
    on_devices_changed: OnDevicesChanged,
    shutdown_tx: watch::Sender<bool>,
}

impl WebDropHandle {
    pub fn add_files(&self, paths: Vec<String>) -> Vec<WebDropFile> {
        let mut guard = self.shared_files.write().unwrap();
        for p in paths {
            let pb = PathBuf::from(&p);
            if let Ok(meta) = fs::metadata(&pb) {
                if meta.is_file() {
                    if guard.iter().any(|existing| existing.path == p) {
                        continue;
                    }
                    let name = pb
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("file.bin")
                        .to_string();
                    let index = guard.len();
                    guard.push(WebDropFile {
                        index,
                        name,
                        path: p,
                        size: meta.len(),
                    });
                }
            }
        }
        guard.clone()
    }

    pub fn set_device_approval(&self, device_key: &str, approve: bool) -> Vec<WebDropDeviceRequest> {
        let list = {
            let mut guard = self.devices.write().unwrap();
            if let Some(entry) = guard.get_mut(device_key) {
                entry.status = if approve {
                    "approved".to_string()
                } else {
                    "denied".to_string()
                };
            }
            sorted_devices(&guard)
        };
        (self.on_devices_changed)(list.clone());
        list
    }

    pub fn list_devices(&self) -> Vec<WebDropDeviceRequest> {
        let guard = self.devices.read().unwrap();
        sorted_devices(&guard)
    }

    pub fn set_clipboard_text(&self, text: String) {
        *self.shared_clipboard_text.write().unwrap() = text;
    }

    pub fn get_clipboard_text(&self) -> String {
        self.shared_clipboard_text.read().unwrap().clone()
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn sorted_devices(map: &HashMap<String, WebDropDeviceRequest>) -> Vec<WebDropDeviceRequest> {
    let mut list: Vec<WebDropDeviceRequest> = map.values().cloned().collect();
    list.sort_by(|a, b| b.requested_at.cmp(&a.requested_at));
    list
}

fn describe_user_agent(ua: &str) -> String {
    let lower = ua.to_ascii_lowercase();
    let os = if lower.contains("iphone") {
        "iPhone"
    } else if lower.contains("ipad") {
        "iPad"
    } else if lower.contains("android") {
        "Android"
    } else if lower.contains("windows") {
        "Windows"
    } else if lower.contains("mac os") || lower.contains("macintosh") {
        "macOS"
    } else if lower.contains("linux") {
        "Linux"
    } else {
        "Thiết bị di động"
    };

    let browser = if lower.contains("edg") {
        "Edge"
    } else if lower.contains("crios") || lower.contains("chrome") {
        "Chrome"
    } else if lower.contains("fxios") || lower.contains("firefox") {
        "Firefox"
    } else if lower.contains("safari") {
        "Safari"
    } else {
        ""
    };

    if browser.is_empty() {
        os.to_string()
    } else {
        format!("{} ({})", os, browser)
    }
}

pub fn generate_session_token() -> String {
    let mut bytes = [0u8; 16]; // 128-bit token
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Constant-time token validation for Web Drop query auth.
pub fn validate_token(provided: Option<&str>, expected: &str) -> bool {
    let Some(got) = provided else {
        return false;
    };
    let a = got.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn generate_qr_svg(content: &str) -> Result<String, String> {
    let code = QrCode::new(content.as_bytes()).map_err(|e| format!("QR error: {}", e))?;
    let svg_xml = code
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .dark_color(svg::Color("#060911"))
        .light_color(svg::Color("#FFFFFF"))
        .build();
    Ok(svg_xml)
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

#[allow(clippy::too_many_arguments)]
pub async fn start_web_drop_server(
    lan_ip: String,
    preferred_port: u16,
    use_https: bool,
    app_data_dir: PathBuf,
    download_dir: PathBuf,
    organize_by_date: bool,
    initial_paths: Vec<String>,
    initial_clipboard_text: String,
    ttl_secs: u64,
    on_uploaded: OnFileUploaded,
    on_devices_changed: OnDevicesChanged,
    on_clipboard_from_mobile: OnClipboardFromMobile,
    on_expired: OnSessionExpired,
) -> Result<WebDropHandle, String> {
    let listener =
        match TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, preferred_port))).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
                .await
                .map_err(|e| format!("Không thể mở cổng Web Drop: {}", e))?,
        };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();

    let (tls_acceptor, cert_pem): (Option<TlsAcceptor>, Option<String>) = if use_https {
        let mut sans = vec![lan_ip.clone(), "localhost".to_string(), "127.0.0.1".to_string()];
        sans.sort();
        sans.dedup();
        let certified = rcgen::generate_simple_self_signed(sans)
            .map_err(|e| format!("Lỗi tạo chứng chỉ HTTPS tự ký: {}", e))?;
        let pem = certified.cert.pem();
        let cert_der = CertificateDer::from(certified.cert.der().to_vec());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.key_pair.serialize_der(),
        ));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls_cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("Lỗi cấu hình TLS: {}", e))?
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .map_err(|e| format!("Lỗi nạp chứng chỉ TLS: {}", e))?;
        (Some(TlsAcceptor::from(Arc::new(tls_cfg))), Some(pem))
    } else {
        (None, None)
    };

    let token = generate_session_token();
    let scheme = if use_https { "https" } else { "http" };
    let url = format!("{}://{}:{}/?token={}", scheme, lan_ip, port, token);
    let qr_svg = generate_qr_svg(&url)?;
    let expires_at = now_unix().saturating_add(ttl_secs);

    let shared_files = Arc::new(RwLock::new(Vec::<WebDropFile>::new()));
    let devices = Arc::new(RwLock::new(HashMap::<String, WebDropDeviceRequest>::new()));
    let shared_clipboard_text = Arc::new(RwLock::new(initial_clipboard_text));
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let mut handle = WebDropHandle {
        info: WebDropSessionInfo {
            url,
            port,
            token: token.clone(),
            qr_svg,
            files: Vec::new(),
            expires_at,
            ttl_secs,
            is_https: use_https,
        },
        shared_files: shared_files.clone(),
        devices: devices.clone(),
        shared_clipboard_text: shared_clipboard_text.clone(),
        on_devices_changed: on_devices_changed.clone(),
        shutdown_tx: shutdown_tx.clone(),
    };

    let files = handle.add_files(initial_paths);
    handle.info.files = files;

    // Auto-expiry watchdog (closes server after 10 minutes to prevent abandoned QR hijack)
    if ttl_secs > 0 {
        let mut exp_shutdown_rx = shutdown_rx.clone();
        let exp_shutdown_tx = shutdown_tx;
        tokio::spawn(async move {
            tokio::select! {
                _ = exp_shutdown_rx.changed() => {}
                _ = tokio::time::sleep(Duration::from_secs(ttl_secs)) => {
                    let _ = exp_shutdown_tx.send(true);
                    on_expired();
                }
            }
        });
    }

    let token_arc = Arc::new(token);
    let app_dir_arc = Arc::new(app_data_dir);
    let dl_dir = Arc::new(download_dir);
    let cert_pem_arc = Arc::new(cert_pem);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = listener.accept() => {
                    if let Ok((stream, addr)) = accept_res {
                        let _ = stream.set_nodelay(true);
                        let acceptor = tls_acceptor.clone();
                        let cert_pem = cert_pem_arc.clone();
                        let tok = token_arc.clone();
                        let files_ref = shared_files.clone();
                        let devices_ref = devices.clone();
                        let clip_ref = shared_clipboard_text.clone();
                        let app_dir = app_dir_arc.clone();
                        let dl = dl_dir.clone();
                        let cb = on_uploaded.clone();
                        let dev_cb = on_devices_changed.clone();
                        let clip_cb = on_clipboard_from_mobile.clone();
                        tokio::spawn(async move {
                            if let Some(acc) = acceptor {
                                if let Ok(tls_stream) = acc.accept(stream).await {
                                    let _ = handle_http_client(
                                        tls_stream,
                                        addr.ip(),
                                        &tok,
                                        expires_at,
                                        cert_pem,
                                        files_ref,
                                        devices_ref,
                                        clip_ref,
                                        app_dir,
                                        dl,
                                        organize_by_date,
                                        cb,
                                        dev_cb,
                                        clip_cb,
                                    )
                                    .await;
                                }
                            } else {
                                let _ = handle_http_client(
                                    stream,
                                    addr.ip(),
                                    &tok,
                                    expires_at,
                                    cert_pem,
                                    files_ref,
                                    devices_ref,
                                    clip_ref,
                                    app_dir,
                                    dl,
                                    organize_by_date,
                                    cb,
                                    dev_cb,
                                    clip_cb,
                                )
                                .await;
                            }
                        });
                    }
                }
            }
        }
    });

    Ok(handle)
}

#[allow(clippy::too_many_arguments)]
async fn handle_http_client<S>(
    mut stream: S,
    peer_ip: IpAddr,
    expected_token: &str,
    expires_at: u64,
    cert_pem: Arc<Option<String>>,
    shared_files: Arc<RwLock<Vec<WebDropFile>>>,
    devices: Arc<RwLock<HashMap<String, WebDropDeviceRequest>>>,
    shared_clipboard_text: Arc<RwLock<String>>,
    app_data_dir: Arc<PathBuf>,
    download_dir: Arc<PathBuf>,
    organize_by_date: bool,
    on_uploaded: OnFileUploaded,
    on_devices_changed: OnDevicesChanged,
    on_clipboard_from_mobile: OnClipboardFromMobile,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{

    // Read HTTP headers up to \r\n\r\n
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            write_simple_response(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"Headers too large",
            )
            .await?;
            return Ok(());
        }
    };

    if now_unix() >= expires_at {
        write_simple_response(
            &mut stream,
            "410 Gone",
            "text/plain; charset=utf-8",
            b"Session expired (10-minute anti-hijack limit). Generate a new QR code on the PC.",
        )
        .await?;
        return Ok(());
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let leftover = &buf[header_end + 4..];

    let mut lines = header_str.lines();
    let Some(request_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let (path, query_str) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query_str);

    if !validate_token(query.get("token").map(|s| s.as_str()), expected_token) {
        write_simple_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Forbidden: invalid or missing session token",
        )
        .await?;
        return Ok(());
    }

    // Anti-hijack per-device approval gate (or auto-approve if browser_id remembered < 24h)
    let device_key = peer_ip.to_string();
    let ua = headers.get("user-agent").cloned().unwrap_or_default();
    let label = describe_user_agent(&ua);
    let browser_id = headers
        .get("x-browser-id")
        .cloned()
        .or_else(|| query.get("bid").cloned())
        .filter(|b| valid_browser_id(b));
    let remembered = browser_id
        .as_deref()
        .map(|b| is_browser_remembered(&app_data_dir, b))
        .unwrap_or(false);

    let (status, updated_devices_list) = {
        let mut guard = devices.write().unwrap();
        if let Some(existing) = guard.get_mut(&device_key) {
            if existing.status == "pending" && remembered {
                existing.status = "approved".to_string();
                ("approved".to_string(), Some(sorted_devices(&guard)))
            } else {
                (existing.status.clone(), None)
            }
        } else {
            let initial_status = if remembered { "approved" } else { "pending" };
            guard.insert(
                device_key.clone(),
                WebDropDeviceRequest {
                    device_key: device_key.clone(),
                    ip: device_key.clone(),
                    device_label: label.clone(),
                    user_agent: ua.chars().take(160).collect(),
                    status: initial_status.to_string(),
                    requested_at: now_unix(),
                },
            );
            (initial_status.to_string(), Some(sorted_devices(&guard)))
        }
    };
    if let Some(list) = updated_devices_list {
        on_devices_changed(list);
    }

    // Allow status polling endpoint for the mobile waiting screen
    if method == "GET" && path == "/api/approval-status" {
        let body = serde_json::json!({ "status": status, "remembered": remembered }).to_string();
        write_simple_response(
            &mut stream,
            "200 OK",
            "application/json; charset=utf-8",
            body.as_bytes(),
        )
        .await?;
        return Ok(());
    }

    if status == "denied" {
        write_simple_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Access denied by PC owner.",
        )
        .await?;
        return Ok(());
    }

    if status != "approved" {
        if method == "GET" && path == "/" {
            let html = render_approval_waiting_page(expected_token, &label, &device_key);
            write_simple_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await?;
        } else {
            write_simple_response(
                &mut stream,
                "403 Forbidden",
                "text/plain; charset=utf-8",
                b"Waiting for device approval on PC.",
            )
            .await?;
        }
        return Ok(());
    }

    if method == "GET" && path == "/ca.crt" {
        if let Some(ref pem) = *cert_pem {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/x-x509-ca-cert\r\nContent-Disposition: attachment; filename=\"ljruidrop-lan.crt\"\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                pem.len()
            );
            stream.write_all(head.as_bytes()).await?;
            stream.write_all(pem.as_bytes()).await?;
            stream.flush().await?;
        } else {
            write_simple_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"HTTPS is not enabled for this session.",
            )
            .await?;
        }
        return Ok(());
    }

    match (method, path) {
        ("GET", "/") => {
            let html = render_mobile_page(expected_token, cert_pem.is_some(), expires_at);
            write_simple_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            )
            .await?;
        }
        ("GET", "/manifest.webmanifest") => {
            let manifest = serde_json::json!({
                "name": "LjruiDrop Web Drop",
                "short_name": "LjruiDrop",
                "start_url": format!("/?token={}", expected_token),
                "display": "standalone",
                "background_color": "#060911",
                "theme_color": "#00D4FF",
                "icons": [
                    {
                        "src": format!("/icon.png?token={}", expected_token),
                        "sizes": "256x256",
                        "type": "image/png"
                    }
                ],
                "share_target": {
                    "action": format!("/share-target?token={}", expected_token),
                    "method": "POST",
                    "enctype": "multipart/form-data",
                    "params": {
                        "title": "title",
                        "text": "text",
                        "url": "url",
                        "files": [
                            {
                                "name": "files",
                                "accept": ["*/*"]
                            }
                        ]
                    }
                }
            })
            .to_string();
            write_simple_response(
                &mut stream,
                "200 OK",
                "application/manifest+json; charset=utf-8",
                manifest.as_bytes(),
            )
            .await?;
        }
        ("GET", "/sw.js") => {
            let sw = concat!(
                "self.addEventListener('install', () => self.skipWaiting());\n",
                "self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()));\n",
                "self.addEventListener('fetch', () => {});\n"
            );
            write_simple_response(
                &mut stream,
                "200 OK",
                "application/javascript; charset=utf-8",
                sw.as_bytes(),
            )
            .await?;
        }
        ("GET", "/icon.png") => {
            write_simple_response(&mut stream, "200 OK", "image/png", MOBILE_ICON_PNG).await?;
        }
        ("GET", "/api/clipboard") => {
            let text = shared_clipboard_text.read().unwrap().clone();
            let body = serde_json::json!({
                "text": text,
                "remembered": remembered,
            })
            .to_string();
            write_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                body.as_bytes(),
            )
            .await?;
        }
        ("POST", "/api/clipboard") => {
            let content_len: u64 = headers
                .get("content-length")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let raw_body =
                match read_request_body(&mut stream, leftover, content_len, 1024 * 1024).await {
                    Ok(b) => b,
                    Err(_) => {
                        write_simple_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json",
                            br#"{"ok":false,"error":"Body too large or truncated"}"#,
                        )
                        .await?;
                        return Ok(());
                    }
                };
            #[derive(Deserialize)]
            struct ClipReq {
                text: String,
            }
            let Ok(parsed) = serde_json::from_slice::<ClipReq>(&raw_body) else {
                write_simple_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"error":"Invalid JSON"}"#,
                )
                .await?;
                return Ok(());
            };
            *shared_clipboard_text.write().unwrap() = parsed.text.clone();
            on_clipboard_from_mobile(parsed.text);
            write_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                br#"{"ok":true}"#,
            )
            .await?;
        }
        ("POST", "/api/remember") => {
            let content_len: u64 = headers
                .get("content-length")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let raw_body = read_request_body(&mut stream, leftover, content_len, 4096)
                .await
                .unwrap_or_default();
            #[derive(Deserialize, Default)]
            struct RememberReq {
                browser_id: Option<String>,
                remember: Option<bool>,
            }
            let parsed = serde_json::from_slice::<RememberReq>(&raw_body).unwrap_or_default();
            let bid = parsed.browser_id.or(browser_id).unwrap_or_default();
            let should_remember = parsed.remember.unwrap_or(true);
            if !valid_browser_id(&bid) {
                write_simple_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"ok":false,"error":"Missing or invalid browser_id"}"#,
                )
                .await?;
                return Ok(());
            }
            if should_remember {
                let entry = remember_browser_device(&app_data_dir, &bid, &label, &ua);
                let body = serde_json::json!({
                    "ok": true,
                    "remembered": true,
                    "expires_at": entry.map(|e| e.expires_at).unwrap_or(0),
                })
                .to_string();
                write_simple_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
                .await?;
            } else {
                revoke_remembered_browser(&app_data_dir, &bid);
                write_simple_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    br#"{"ok":true,"remembered":false}"#,
                )
                .await?;
            }
        }
        ("GET", "/api/files") => {
            let list = shared_files.read().unwrap().clone();
            let payload: Vec<serde_json::Value> = list
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "index": f.index,
                        "name": f.name,
                        "size": f.size,
                        "is_image": image_mime_for_path(&f.path).is_some(),
                    })
                })
                .collect();
            let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"[]".to_vec());
            write_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &body,
            )
            .await?;
        }
        ("GET", p) if p.starts_with("/preview/") => {
            let idx_str = &p["/preview/".len()..];
            let Ok(idx) = idx_str.parse::<usize>() else {
                write_simple_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid index")
                    .await?;
                return Ok(());
            };
            let file_opt = shared_files.read().unwrap().get(idx).cloned();
            let Some(file_entry) = file_opt else {
                write_simple_response(&mut stream, "404 Not Found", "text/plain", b"File not found")
                    .await?;
                return Ok(());
            };
            let Some(mime) = image_mime_for_path(&file_entry.path) else {
                write_simple_response(&mut stream, "415 Unsupported Media Type", "text/plain", b"Not an image")
                    .await?;
                return Ok(());
            };
            if file_entry.size > 15 * 1024 * 1024 {
                write_simple_response(&mut stream, "413 Payload Too Large", "text/plain", b"Preview too large")
                    .await?;
                return Ok(());
            }
            match tokio::fs::read(&file_entry.path).await {
                Ok(bytes) => {
                    write_simple_response(&mut stream, "200 OK", mime, &bytes).await?;
                }
                Err(_) => {
                    write_simple_response(&mut stream, "404 Not Found", "text/plain", b"File unavailable")
                        .await?;
                }
            }
        }
        ("GET", p) | ("HEAD", p) if p.starts_with("/download/") => {
            let idx_str = &p["/download/".len()..];
            let Ok(idx) = idx_str.parse::<usize>() else {
                write_simple_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid index")
                    .await?;
                return Ok(());
            };
            let file_opt = shared_files.read().unwrap().get(idx).cloned();
            let Some(file_entry) = file_opt else {
                write_simple_response(&mut stream, "404 Not Found", "text/plain", b"File not found")
                    .await?;
                return Ok(());
            };
            let is_head = method == "HEAD";
            let range_hdr = headers.get("range").map(|s| s.as_str());
            stream_file_download(&mut stream, &file_entry, is_head, range_hdr).await?;
        }
        ("POST", "/share-target") => {
            let content_len: u64 = headers
                .get("content-length")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let content_type = headers.get("content-type").cloned().unwrap_or_default();
            handle_share_target(
                &mut stream,
                leftover,
                content_len,
                &content_type,
                expected_token,
                &download_dir,
                organize_by_date,
                &shared_clipboard_text,
                on_uploaded,
                on_clipboard_from_mobile,
            )
            .await?;
        }
        ("POST", "/upload") => {
            let content_len: u64 = headers
                .get("content-length")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let raw_name = query
                .get("name")
                .cloned()
                .unwrap_or_else(|| "mobile_upload.bin".to_string());
            handle_streaming_upload(
                &mut stream,
                leftover,
                content_len,
                &raw_name,
                &download_dir,
                organize_by_date,
                on_uploaded,
            )
            .await?;
        }
        _ => {
            write_simple_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")
                .await?;
        }
    }

    Ok(())
}

async fn handle_streaming_upload<S>(
    stream: &mut S,
    leftover: &[u8],
    content_length: u64,
    raw_name: &str,
    download_dir: &Path,
    organize_by_date: bool,
    on_uploaded: OnFileUploaded,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let base_name = raw_name
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("mobile_upload.bin");
    let safe_rel =
        sanitize_relative_path(base_name).unwrap_or_else(|_| PathBuf::from("mobile_upload.bin"));

    let target_root = if organize_by_date {
        download_dir.join(today_date_folder())
    } else {
        download_dir.to_path_buf()
    };
    fs::create_dir_all(&target_root)?;

    let final_path = unique_dest_path(&target_root, &safe_rel);
    let part_path = PathBuf::from(format!("{}.ljruidrop.part", final_path.display()));
    let started = Instant::now();

    let mut file = AsyncFile::create(&part_path).await?;
    let mut hasher = blake3::Hasher::new();
    let mut received: u64 = 0;

    if !leftover.is_empty() {
        let take = (content_length as usize).min(leftover.len());
        file.write_all(&leftover[..take]).await?;
        hasher.update(&leftover[..take]);
        received += take as u64;
    }

    let mut buf = vec![0u8; STREAM_BUF_SIZE];
    while received < content_length {
        let remaining = (content_length - received) as usize;
        let to_read = remaining.min(buf.len());
        let n = stream.read(&mut buf[..to_read]).await?;
        if n == 0 {
            let _ = fs::remove_file(&part_path);
            write_simple_response(
                stream,
                "400 Bad Request",
                "application/json",
                br#"{"ok":false,"error":"Unexpected EOF during upload"}"#,
            )
            .await?;
            return Ok(());
        }
        file.write_all(&buf[..n]).await?;
        hasher.update(&buf[..n]);
        received += n as u64;
    }

    file.flush().await?;
    drop(file);
    let _hash = hasher.finalize();

    fs::rename(&part_path, &final_path)?;

    let saved_str = final_path.to_string_lossy().to_string();
    let display_name = final_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(base_name)
        .to_string();
    let secs = started.elapsed().as_secs_f64().max(0.01);
    let avg_speed = (received as f64 / (1024.0 * 1024.0)) / secs;
    let ts = now_unix();

    let hist_item = TransferHistoryItem {
        id: Uuid::new_v4().to_string(),
        direction: TransferDirection::Receive,
        peer_name: "Web Drop (Điện thoại)".to_string(),
        file_name: display_name.clone(),
        file_count: 1,
        total_bytes: received,
        avg_speed_mbps: avg_speed,
        verified_blake3: true,
        status: TransferStatus::Completed,
        timestamp: ts,
        saved_paths: vec![saved_str.clone()],
        is_clipboard: false,
        quick_text: None,
    };
    let notice = WebDropReceivedNotice {
        file_name: display_name.clone(),
        saved_path: saved_str,
        size: received,
        timestamp: ts,
    };
    on_uploaded(hist_item, notice);

    let body = serde_json::json!({
        "ok": true,
        "name": display_name,
        "size": received,
    })
    .to_string();
    write_simple_response(
        stream,
        "200 OK",
        "application/json; charset=utf-8",
        body.as_bytes(),
    )
    .await?;
    Ok(())
}

fn build_content_disposition(name: &str) -> String {
    let mut ascii_fallback = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '"' | '\\' | '\r' | '\n') || c.is_control() {
            continue;
        }
        ascii_fallback.push(if c.is_ascii() { c } else { '_' });
    }
    if ascii_fallback.is_empty() {
        ascii_fallback.push_str("download");
    }

    let clean_utf8: String = name
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n') && !c.is_control())
        .collect();
    let utf8_source = if clean_utf8.is_empty() {
        "download"
    } else {
        clean_utf8.as_str()
    };
    let mut encoded = String::with_capacity(utf8_source.len());
    for &b in utf8_source.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~') {
            encoded.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{:02X}", b);
        }
    }

    format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii_fallback, encoded
    )
}

/// Returns `None` if header is not a valid single byte-range (caller falls back to 200),
/// `Some(Err(()))` if syntactically valid but unsatisfiable (416),
/// `Some(Ok((start, end)))` for an inclusive byte range within `0..size`.
fn parse_byte_range(range_hdr: &str, size: u64) -> Option<Result<(u64, u64), ()>> {
    let trimmed = range_hdr.trim();
    let prefix = trimmed.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes=") {
        return None;
    }
    let spec = trimmed[6..].trim();
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 || size == 0 {
            return Some(Err(()));
        }
        return Some(Ok((size.saturating_sub(suffix), size - 1)));
    }

    let start: u64 = start_s.parse().ok()?;
    if end_s.is_empty() {
        if start >= size {
            return Some(Err(()));
        }
        return Some(Ok((start, size - 1)));
    }

    let end: u64 = end_s.parse().ok()?;
    if start > end {
        return None;
    }
    if start >= size {
        return Some(Err(()));
    }
    Some(Ok((start, end.min(size - 1))))
}

async fn stream_file_download<S>(
    stream: &mut S,
    entry: &WebDropFile,
    is_head: bool,
    range_hdr: Option<&str>,
) -> std::io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let mut file = match AsyncFile::open(&entry.path).await {
        Ok(f) => f,
        Err(_) => {
            if is_head {
                stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")
                    .await?;
                stream.flush().await?;
            } else {
                write_simple_response(stream, "404 Not Found", "text/plain", b"File unavailable")
                    .await?;
            }
            return Ok(());
        }
    };
    let size = file.metadata().await?.len();
    let disposition = build_content_disposition(&entry.name);

    let (status_line, content_range_hdr, start, content_len) = match range_hdr.and_then(|h| parse_byte_range(h, size)) {
        Some(Err(())) => {
            let hdr = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                size
            );
            stream.write_all(hdr.as_bytes()).await?;
            stream.flush().await?;
            return Ok(());
        }
        Some(Ok((s, e))) => (
            "HTTP/1.1 206 Partial Content",
            format!("Content-Range: bytes {}-{}/{}\r\n", s, e, size),
            s,
            e - s + 1,
        ),
        None => ("HTTP/1.1 200 OK", String::new(), 0, size),
    };

    let header = format!(
        "{}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{}Accept-Ranges: bytes\r\nContent-Disposition: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status_line, content_len, content_range_hdr, disposition
    );
    stream.write_all(header.as_bytes()).await?;

    if is_head {
        stream.flush().await?;
        return Ok(());
    }

    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }

    let mut remaining = content_len;
    let mut buf = vec![0u8; STREAM_BUF_SIZE];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..to_read]).await?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n]).await?;
        remaining -= n as u64;
    }
    stream.flush().await?;
    Ok(())
}

async fn read_request_body<S>(
    stream: &mut S,
    leftover: &[u8],
    content_length: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, ()>
where
    S: AsyncRead + Unpin,
{
    let target_len = content_length as usize;
    if target_len > max_bytes {
        return Err(());
    }
    let mut body = Vec::with_capacity(target_len);
    let take = target_len.min(leftover.len());
    body.extend_from_slice(&leftover[..take]);
    let mut buf = [0u8; 4096];
    while body.len() < target_len {
        let to_read = (target_len - body.len()).min(buf.len());
        let Ok(n) = stream.read(&mut buf[..to_read]).await else {
            return Err(());
        };
        if n == 0 {
            return Err(());
        }
        body.extend_from_slice(&buf[..n]);
    }
    Ok(body)
}

async fn write_simple_response<S>(
    stream: &mut S,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

const MAX_SHARE_TARGET_BYTES: usize = 64 * 1024 * 1024;

fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    for part in content_type.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("boundary=").or_else(|| {
            trimmed
                .get(..9)
                .filter(|p| p.eq_ignore_ascii_case("boundary="))
                .map(|_| &trimmed[9..])
        }) {
            let clean = val.trim().trim_matches('"').to_string();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|pos| start + pos)
}

fn parse_disposition_param(header_line: &str, key: &str) -> Option<String> {
    let needle = format!("{}=", key);
    for seg in header_line.split(';') {
        let t = seg.trim();
        if t.len() >= needle.len() && t[..needle.len()].eq_ignore_ascii_case(&needle) {
            let val = t[needle.len()..].trim().trim_matches('"');
            return Some(val.to_string());
        }
    }
    None
}

struct MultipartItem<'a> {
    name: String,
    filename: Option<String>,
    data: &'a [u8],
}

fn parse_multipart_form<'a>(body: &'a [u8], boundary: &str) -> Vec<MultipartItem<'a>> {
    let marker = format!("--{}", boundary).into_bytes();
    let mut items = Vec::new();
    let mut cursor = match find_bytes(body, &marker, 0) {
        Some(pos) => pos + marker.len(),
        None => return items,
    };

    loop {
        if body[cursor..].starts_with(b"--") {
            break;
        }
        if body[cursor..].starts_with(b"\r\n") {
            cursor += 2;
        } else if body[cursor..].starts_with(b"\n") {
            cursor += 1;
        } else {
            break;
        }

        let Some(rel_hdr_end) = find_header_end(&body[cursor..]) else {
            break;
        };
        let hdr_str = String::from_utf8_lossy(&body[cursor..cursor + rel_hdr_end]);
        let data_start = cursor + rel_hdr_end + 4;

        let Some(next_marker) = find_bytes(body, &marker, data_start) else {
            break;
        };
        let mut data_end = next_marker;
        if data_end >= 2 && &body[data_end - 2..data_end] == b"\r\n" {
            data_end -= 2;
        } else if data_end >= 1 && body[data_end - 1] == b'\n' {
            data_end -= 1;
        }

        let mut field_name = String::new();
        let mut filename = None;
        for line in hdr_str.lines() {
            if line.to_ascii_lowercase().starts_with("content-disposition:") {
                if let Some(n) = parse_disposition_param(line, "name") {
                    field_name = n;
                }
                if let Some(f) = parse_disposition_param(line, "filename") {
                    if !f.trim().is_empty() {
                        filename = Some(f);
                    }
                }
            }
        }

        items.push(MultipartItem {
            name: field_name,
            filename,
            data: &body[data_start..data_end],
        });
        cursor = next_marker + marker.len();
    }

    items
}

#[allow(clippy::too_many_arguments)]
async fn handle_share_target<S>(
    stream: &mut S,
    leftover: &[u8],
    content_length: u64,
    content_type: &str,
    expected_token: &str,
    download_dir: &Path,
    organize_by_date: bool,
    shared_clipboard_text: &Arc<RwLock<String>>,
    on_uploaded: OnFileUploaded,
    on_clipboard_from_mobile: OnClipboardFromMobile,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let Ok(body) =
        read_request_body(stream, leftover, content_length, MAX_SHARE_TARGET_BYTES).await
    else {
        write_simple_response(
            stream,
            "400 Bad Request",
            "text/plain; charset=utf-8",
            b"Share payload too large or truncated",
        )
        .await?;
        return Ok(());
    };

    let mut saved_count = 0usize;
    let mut text_parts: Vec<String> = Vec::new();

    if let Some(boundary) = extract_multipart_boundary(content_type) {
        let parts = parse_multipart_form(&body, &boundary);
        for part in parts {
            if let Some(raw_filename) = part.filename {
                let base_name = raw_filename
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("shared_file.bin");
                let safe_rel = sanitize_relative_path(base_name)
                    .unwrap_or_else(|_| PathBuf::from("shared_file.bin"));
                let target_root = if organize_by_date {
                    download_dir.join(today_date_folder())
                } else {
                    download_dir.to_path_buf()
                };
                fs::create_dir_all(&target_root)?;
                let final_path = unique_dest_path(&target_root, &safe_rel);
                let part_path = PathBuf::from(format!("{}.ljruidrop.part", final_path.display()));
                fs::write(&part_path, part.data)?;
                fs::rename(&part_path, &final_path)?;

                let size = part.data.len() as u64;
                let saved_str = final_path.to_string_lossy().to_string();
                let display_name = final_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(base_name)
                    .to_string();
                let ts = now_unix();
                let hist_item = TransferHistoryItem {
                    id: Uuid::new_v4().to_string(),
                    direction: TransferDirection::Receive,
                    peer_name: "Web Share Target".to_string(),
                    file_name: display_name.clone(),
                    file_count: 1,
                    total_bytes: size,
                    avg_speed_mbps: 0.0,
                    verified_blake3: true,
                    status: TransferStatus::Completed,
                    timestamp: ts,
                    saved_paths: vec![saved_str.clone()],
                    is_clipboard: false,
                    quick_text: None,
                };
                let notice = WebDropReceivedNotice {
                    file_name: display_name,
                    saved_path: saved_str,
                    size,
                    timestamp: ts,
                };
                on_uploaded(hist_item, notice);
                saved_count += 1;
            } else if matches!(part.name.as_str(), "title" | "text" | "url") {
                let val = String::from_utf8_lossy(part.data).trim().to_string();
                if !val.is_empty() && !text_parts.contains(&val) {
                    text_parts.push(val);
                }
            }
        }
    } else {
        let form = parse_query(&String::from_utf8_lossy(&body));
        for key in ["title", "text", "url"] {
            if let Some(val) = form.get(key) {
                let t = val.trim().to_string();
                if !t.is_empty() && !text_parts.contains(&t) {
                    text_parts.push(t);
                }
            }
        }
    }

    let sent_clip = if !text_parts.is_empty() {
        let combined = text_parts.join("\n");
        *shared_clipboard_text.write().unwrap() = combined.clone();
        on_clipboard_from_mobile(combined);
        true
    } else {
        false
    };

    let redirect_url = format!("/?token={}", expected_token);
    let summary = match (saved_count > 0, sent_clip) {
        (true, true) => format!("Đã nhận {} tệp và nội dung Clipboard lên PC.", saved_count),
        (true, false) => format!("Đã nhận {} tệp chia sẻ vào thư mục PC.", saved_count),
        (false, true) => "Đã gửi văn bản/liên kết lên Clipboard PC.".to_string(),
        (false, false) => "Không có dữ liệu nào trong yêu cầu chia sẻ.".to_string(),
    };
    let html = format!(
        r##"<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<meta http-equiv="refresh" content="2;url={url}" />
<title>LjruiDrop Share Target</title>
<style>
  body {{ margin:0; min-height:100vh; display:flex; align-items:center; justify-content:center; padding:20px; background:#060911; color:#E2E8F0; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; }}
  .card {{ max-width:400px; width:100%; background:#0B101D; border:1px solid rgba(0,212,255,0.28); border-radius:16px; padding:22px; text-align:center; }}
  a {{ display:inline-block; margin-top:14px; padding:10px 16px; border-radius:10px; background:linear-gradient(90deg,#00D4FF,#2563EB); color:#020617; font-weight:700; text-decoration:none; font-size:13px; }}
</style>
</head>
<body>
  <div class="card">
    <h2 style="margin:0 0 8px;color:#fff;font-size:18px">Đã chuyển sang PC</h2>
    <p style="margin:0;font-size:13px;color:#94A3B8">{summary}</p>
    <a href="{url}">Quay lại Web Drop</a>
  </div>
</body>
</html>"##,
        url = redirect_url,
        summary = escape_html(&summary),
    );
    write_simple_response(stream, "200 OK", "text/html; charset=utf-8", html.as_bytes()).await
}

fn image_mime_for_path(path: &str) -> Option<&'static str> {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn render_approval_waiting_page(token: &str, device_label: &str, ip: &str) -> String {
    format!(
        r##"<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1" />
<title>LjruiDrop — Chờ xác nhận</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; min-height:100vh; display:flex; align-items:center; justify-content:center; padding:20px; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:#060911; color:#E2E8F0; }}
  .card {{ max-width:400px; width:100%; background:#0B101D; border:1px solid rgba(0,212,255,0.22); border-radius:18px; padding:26px; text-align:center; box-shadow:0 20px 60px rgba(0,0,0,0.55); }}
  .ring {{ width:48px; height:48px; border-radius:999px; border:3px solid rgba(0,212,255,0.2); border-top-color:#00D4FF; margin:0 auto 16px; animation:spin 1s linear infinite; }}
  @keyframes spin {{ to {{ transform:rotate(360deg); }} }}
  h1 {{ margin:0 0 8px; font-size:18px; color:#fff; }}
  p {{ margin:0; font-size:13px; color:#94A3B8; line-height:1.5; }}
  .pill {{ display:inline-block; margin-top:14px; padding:6px 12px; border-radius:999px; background:rgba(15,23,42,0.9); border:1px solid rgba(148,163,184,0.16); font-family:monospace; font-size:12px; color:#67E8F9; }}
  #msg {{ margin-top:14px; font-size:12px; color:#94A3B8; }}
</style>
</head>
<body>
  <div class="card">
    <div id="spinner" class="ring"></div>
    <h1 id="title">Đang chờ xác nhận từ PC</h1>
    <p>Chống chiếm phiên QR: Hãy bấm <strong>Chấp nhận</strong> trong cửa sổ Web Drop trên máy tính để bắt đầu truyền tệp.</p>
    <div class="pill">{label} • {ip}</div>
    <p id="msg">Tự động mở khóa ngay sau khi chủ máy tính đồng ý...</p>
  </div>
<script>
const TOKEN = "{token}";
function getBrowserId() {{
  try {{
    let id = localStorage.getItem("ljruidrop_browser_id");
    if (!id) {{
      id = (window.crypto && crypto.randomUUID)
        ? crypto.randomUUID()
        : "wd-" + Math.random().toString(36).slice(2) + "-" + Date.now().toString(36);
      localStorage.setItem("ljruidrop_browser_id", id);
    }}
    return id;
  }} catch {{
    return "";
  }}
}}
const BID = getBrowserId();
async function poll() {{
  try {{
    const url = `/api/approval-status?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`;
    const res = await fetch(url, {{ cache: "no-store", headers: BID ? {{ "X-Browser-Id": BID }} : {{}} }});
    if (res.status === 410) {{
      document.getElementById("spinner").style.display = "none";
      document.getElementById("title").textContent = "Phiên QR đã hết hạn";
      document.getElementById("msg").textContent = "Hãy quét mã QR mới trên máy tính.";
      return;
    }}
    const data = await res.json();
    if (data.status === "approved") {{
      window.location.reload();
      return;
    }}
    if (data.status === "denied") {{
      document.getElementById("spinner").style.display = "none";
      document.getElementById("title").textContent = "Truy cập bị từ chối";
      document.getElementById("msg").textContent = "Chủ máy tính đã từ chối kết nối từ thiết bị này.";
      return;
    }}
  }} catch {{}}
  setTimeout(poll, 1200);
}}
setTimeout(poll, 60);
</script>
</body>
</html>"##,
        token = token,
        label = escape_html(device_label),
        ip = escape_html(ip)
    )
}

fn render_mobile_page(token: &str, is_https: bool, expires_at: u64) -> String {
    let https_badge = if is_https {
        format!(
            r##"<div class="meta" style="margin-top:6px;color:#34D399">🔒 HTTPS cục bộ đang bật (Clipboard 1 chạm &amp; Share PWA sẵn sàng) • <a href="/ca.crt?token={token}" style="color:#67E8F9">Tải chứng chỉ (.crt)</a></div>"##,
            token = token
        )
    } else {
        r##"<div class="meta" style="margin-top:6px;color:#FBBF24">⚠ Chế độ HTTP: hãy bật HTTPS trên PC nếu trình duyệt chặn Dán 1 chạm hoặc Cài PWA Share.</div>"##.to_string()
    };
    format!(
        r##"<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1" />
<meta name="theme-color" content="#00D4FF" />
<meta name="apple-mobile-web-app-capable" content="yes" />
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent" />
<link rel="manifest" href="/manifest.webmanifest?token={token}" />
<link rel="apple-touch-icon" href="/icon.png?token={token}" />
<title>LjruiDrop Web Drop</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{ margin:0; font-family: -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:#060911; color:#E2E8F0; padding:16px; }}
  .wrap {{ max-width:540px; margin:0 auto; }}
  .card {{ background:#0B101D; border:1px solid rgba(148,163,184,0.14); border-radius:16px; padding:16px; margin-bottom:14px; }}
  h1 {{ margin:0 0 4px; font-size:20px; color:#fff; }}
  .sub {{ margin:0 0 12px; font-size:12px; color:#94A3B8; }}
  .dropzone {{ border:2px dashed rgba(0,212,255,0.35); border-radius:14px; padding:16px; text-align:center; background:rgba(6,9,17,0.7); transition:border-color .15s, background .15s; margin-bottom:10px; }}
  .dropzone.over {{ border-color:#00D4FF; background:rgba(0,212,255,0.12); }}
  .btn {{ display:inline-flex; align-items:center; justify-content:center; width:100%; padding:12px 14px; border:0; border-radius:12px; font-weight:700; font-size:14px; cursor:pointer; background:linear-gradient(90deg,#00D4FF,#2563EB); color:#020617; }}
  .btn-sec {{ background:#1E293B; color:#E2E8F0; font-weight:600; border:0; border-radius:9px; padding:7px 11px; font-size:12px; cursor:pointer; }}
  .item {{ background:#060911; border:1px solid rgba(148,163,184,0.12); border-radius:12px; padding:11px 12px; margin-top:10px; font-size:13px; }}
  .row {{ display:flex; align-items:center; justify-content:space-between; gap:10px; }}
  .name {{ overflow:hidden; text-overflow:ellipsis; white-space:nowrap; font-weight:600; color:#F8FAFC; }}
  .meta {{ font-size:11px; color:#94A3B8; margin-top:2px; font-variant-numeric:tabular-nums; }}
  .bar {{ height:6px; border-radius:99px; background:#1E293B; overflow:hidden; margin-top:8px; }}
  .fill {{ height:100%; width:0%; background:linear-gradient(90deg,#00D4FF,#2563EB); transition:width .1s; }}
  .dl {{ border:0; padding:7px 12px; border-radius:9px; background:rgba(0,212,255,0.16); color:#67E8F9; font-size:12px; font-weight:600; flex-shrink:0; cursor:pointer; text-decoration:none; display:inline-flex; align-items:center; justify-content:center; }}
  textarea {{ width:100%; min-height:74px; border-radius:10px; border:1px solid rgba(148,163,184,0.2); background:#060911; color:#F1F5F9; padding:10px; font-size:13px; font-family:inherit; resize:vertical; }}
  .toggle {{ display:flex; align-items:center; justify-content:space-between; gap:10px; margin-top:10px; padding-top:10px; border-top:1px solid rgba(148,163,184,0.12); font-size:12px; color:#CBD5E1; }}
  .toggle input {{ width:18px; height:18px; accent-color:#00D4FF; cursor:pointer; }}
  .pill-row {{ display:flex; flex-wrap:wrap; align-items:center; justify-content:space-between; gap:8px; margin-top:10px; }}
  .pill {{ display:inline-flex; align-items:center; gap:6px; border-radius:999px; padding:4px 10px; font-size:11px; font-weight:600; font-variant-numeric:tabular-nums; background:rgba(15,23,42,0.9); border:1px solid rgba(148,163,184,0.2); color:#CBD5E1; }}
  .pill-warn {{ background:rgba(245,158,11,0.15); border-color:rgba(245,158,11,0.55); color:#FDE68A; }}
  .pill-expired {{ background:rgba(244,63,94,0.15); border-color:rgba(244,63,94,0.5); color:#FDA4AF; }}
  .thumb {{ width:46px; height:46px; border-radius:9px; object-fit:cover; border:1px solid rgba(148,163,184,0.25); flex-shrink:0; background:#0F172A; }}
  .expiry-banner {{ display:none; margin-top:10px; padding:10px 12px; border-radius:10px; background:rgba(245,158,11,0.12); border:1px solid rgba(245,158,11,0.45); color:#FDE68A; font-size:12px; }}
</style>
</head>
<body>
<div class="wrap">
  <div class="card">
    <div class="row">
      <div>
        <h1>LjruiDrop Web Drop</h1>
        <p class="sub" style="margin-bottom:0">PWA 2 chiều LAN • Gửi ảnh/video gốc không nén &amp; Clipboard.</p>
      </div>
      <button id="installBtn" class="btn-sec" style="display:none">Cài PWA</button>
    </div>
    <div class="pill-row">
      <div id="sessionTimer" class="pill">⏳ Phiên QR: --:--</div>
      <div id="queueStatus" class="pill">↑ 0 đang gửi • ↓ 0 đang tải</div>
    </div>
    <div id="expiryWarn" class="expiry-banner">
      <div class="row">
        <span>⚠ Phiên sắp hết hạn! Hãy bấm tạo mã QR mới trên máy tính để không bị ngắt kết nối.</span>
        <button class="btn-sec" onclick="window.location.reload()" style="flex-shrink:0">Kiểm tra</button>
      </div>
    </div>
    <label class="toggle">
      <span>Ghi nhớ trình duyệt này trong 24h</span>
      <input id="rememberChk" type="checkbox" />
    </label>
    <div id="rememberNote" class="meta" style="margin-top:4px"></div>
    {https_badge}
  </div>

  <div class="card">
    <div id="dropzone" class="dropzone">
      <div style="font-size:13px;font-weight:600;color:#fff;margin-bottom:4px">Kéo-thả hoặc chọn nhiều ảnh/video gốc</div>
      <div class="meta">Streaming trực tiếp xuống PC • Không giới hạn dung lượng</div>
    </div>
    <input id="picker" type="file" multiple style="display:none" />
    <button class="btn" onclick="document.getElementById('picker').click()">Chọn ảnh / video / tệp gửi lên PC</button>
    <div id="uploads"></div>
  </div>

  <div class="card">
    <div class="row" style="margin-bottom:8px">
      <strong style="color:#fff;font-size:15px">Clipboard 2 chiều với PC</strong>
      <button class="btn-sec" onclick="loadClipboard()">Đồng bộ từ PC</button>
    </div>
    <textarea id="clipInput" placeholder="Dán hoặc nhập văn bản để gửi lên Clipboard PC..."></textarea>
    <button class="btn" style="margin-top:8px;padding:10px 12px;font-size:13px;background:linear-gradient(90deg,#10B981,#00D4FF)" onclick="pasteAndSendClipboard()">📋 Dán &amp; Gửi ngay từ Clipboard</button>
    <div class="row" style="margin-top:8px">
      <button class="btn-sec" style="flex:1" onclick="copyFromPc()">Copy text từ PC</button>
      <button class="btn" style="flex:1;padding:9px 12px;font-size:13px" onclick="sendClipboardToPc()">Gửi lên Clipboard PC</button>
    </div>
    <div id="clipMsg" class="meta" style="margin-top:6px"></div>
  </div>

  <div class="card">
    <div class="row" style="margin-bottom:6px">
      <strong style="color:#fff;font-size:15px">Tệp PC đang chia sẻ</strong>
      <button class="btn-sec" onclick="loadFiles()">Làm mới</button>
    </div>
    <div id="files" class="sub" style="margin:6px 0 0">Đang tải...</div>
  </div>
</div>
<script>
const TOKEN = "{token}";
const EXPIRES_AT = {expires_at};
let activeUploads = 0;
let activeDownloads = 0;

function updateQueueStatus() {{
  const el = document.getElementById("queueStatus");
  if (!el) return;
  el.textContent = `↑ ${{activeUploads}} đang gửi • ↓ ${{activeDownloads}} đang tải`;
  el.style.borderColor = (activeUploads + activeDownloads > 0)
    ? "rgba(0,212,255,0.5)"
    : "rgba(148,163,184,0.2)";
}}

function updateSessionTimer() {{
  const timerEl = document.getElementById("sessionTimer");
  const warnEl = document.getElementById("expiryWarn");
  if (!timerEl) return;
  const rem = Math.max(0, EXPIRES_AT - Math.floor(Date.now() / 1000));
  const mm = String(Math.floor(rem / 60)).padStart(2, "0");
  const ss = String(rem % 60).padStart(2, "0");
  timerEl.className = "pill";
  if (rem === 0) {{
    timerEl.textContent = "⏳ Phiên QR đã hết hạn";
    timerEl.classList.add("pill-expired");
    if (warnEl) warnEl.style.display = "block";
  }} else if (rem < 60) {{
    timerEl.textContent = `⚠ Sắp hết hạn: ${{mm}}:${{ss}}`;
    timerEl.classList.add("pill-warn");
    if (warnEl) warnEl.style.display = "block";
  }} else {{
    timerEl.textContent = `⏳ Phiên QR còn: ${{mm}}:${{ss}}`;
    if (warnEl) warnEl.style.display = "none";
  }}
}}
updateSessionTimer();
setInterval(updateSessionTimer, 1000);
function getBrowserId() {{
  try {{
    let id = localStorage.getItem("ljruidrop_browser_id");
    if (!id) {{
      id = (window.crypto && crypto.randomUUID)
        ? crypto.randomUUID()
        : "wd-" + Math.random().toString(36).slice(2) + "-" + Date.now().toString(36);
      localStorage.setItem("ljruidrop_browser_id", id);
    }}
    return id;
  }} catch {{
    return "";
  }}
}}
const BID = getBrowserId();
function apiHeaders(extra = {{}}) {{
  const h = Object.assign({{}}, extra);
  if (BID) h["X-Browser-Id"] = BID;
  return h;
}}
if ("serviceWorker" in navigator) {{
  navigator.serviceWorker.register(`/sw.js?token=${{encodeURIComponent(TOKEN)}}`).catch(() => {{}});
}}
let deferredPrompt = null;
window.addEventListener("beforeinstallprompt", (e) => {{
  e.preventDefault();
  deferredPrompt = e;
  const btn = document.getElementById("installBtn");
  btn.style.display = "inline-flex";
  btn.onclick = async () => {{
    if (!deferredPrompt) return;
    deferredPrompt.prompt();
    await deferredPrompt.userChoice;
    deferredPrompt = null;
    btn.style.display = "none";
  }};
}});

function fmt(b) {{
  if (!b) return "0 B";
  const u = ["B","KB","MB","GB"];
  const i = Math.min(Math.floor(Math.log(b)/Math.log(1024)), 3);
  return (b/Math.pow(1024,i)).toFixed(i===0?0:1) + " " + u[i];
}}

const dz = document.getElementById("dropzone");
dz.addEventListener("dragover", (e) => {{ e.preventDefault(); dz.classList.add("over"); }});
dz.addEventListener("dragleave", () => dz.classList.remove("over"));
dz.addEventListener("drop", async (e) => {{
  e.preventDefault();
  dz.classList.remove("over");
  const files = Array.from(e.dataTransfer?.files || []);
  for (const f of files) await uploadOne(f);
}});

document.getElementById("picker").addEventListener("change", async (e) => {{
  const files = Array.from(e.target.files || []);
  for (const f of files) await uploadOne(f);
  e.target.value = "";
}});

function uploadOne(file) {{
  return new Promise((resolve) => {{
    activeUploads++;
    updateQueueStatus();
    const box = document.createElement("div");
    box.className = "item";
    box.innerHTML = `<div class="row"><span class="name"></span><span class="meta pct">0%</span></div><div class="bar"><div class="fill"></div></div>`;
    box.querySelector(".name").textContent = file.name + " (" + fmt(file.size) + ")";
    document.getElementById("uploads").prepend(box);
    const fill = box.querySelector(".fill");
    const pct = box.querySelector(".pct");
    const xhr = new XMLHttpRequest();
    const started = performance.now();
    xhr.open("POST", `/upload?token=${{encodeURIComponent(TOKEN)}}&name=${{encodeURIComponent(file.name)}}&bid=${{encodeURIComponent(BID)}}`);
    if (BID) xhr.setRequestHeader("X-Browser-Id", BID);
    xhr.upload.onprogress = (ev) => {{
      if (ev.lengthComputable) {{
        const p = Math.round((ev.loaded / ev.total) * 100);
        const secs = Math.max(0.05, (performance.now() - started) / 1000);
        const mbps = (ev.loaded / (1024 * 1024)) / secs;
        fill.style.width = p + "%";
        pct.textContent = `${{p}}% • ${{mbps.toFixed(1)}} MB/s`;
      }}
    }};
    xhr.onload = () => {{
      if (xhr.status === 200) {{
        fill.style.width = "100%";
        pct.textContent = "Đã gửi";
        pct.style.color = "#34D399";
      }} else {{
        pct.textContent = "Lỗi " + xhr.status;
        pct.style.color = "#FB7185";
      }}
      activeUploads = Math.max(0, activeUploads - 1);
      updateQueueStatus();
      resolve();
    }};
    xhr.onerror = () => {{
      pct.textContent = "Mất kết nối";
      pct.style.color = "#FB7185";
      activeUploads = Math.max(0, activeUploads - 1);
      updateQueueStatus();
      resolve();
    }};
    xhr.send(file);
  }});
}}

const IS_IOS = /iPad|iPhone|iPod/.test(navigator.userAgent) ||
  (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const MAX_BLOB_DOWNLOAD_BYTES = 50 * 1024 * 1024; // 50 MB

async function downloadWithProgress(f, btnEl, statusEl, fillEl, barEl) {{
  const url = `/download/${{f.index}}?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`;
  activeDownloads++;
  updateQueueStatus();
  btnEl.disabled = true;
  btnEl.textContent = "Đang tải...";
  barEl.style.display = "block";
  const started = performance.now();
  try {{
    const res = await fetch(url, {{ headers: apiHeaders() }});
    if (!res.ok) throw new Error("HTTP " + res.status);
    if (!res.body || !res.body.getReader) {{
      window.location.href = url;
      return;
    }}
    const total = Number(res.headers.get("Content-Length") || f.size || 0);
    const reader = res.body.getReader();
    const chunks = [];
    let loaded = 0;
    while (true) {{
      const {{ done, value }} = await reader.read();
      if (done) break;
      chunks.push(value);
      loaded += value.byteLength;
      const secs = Math.max(0.05, (performance.now() - started) / 1000);
      const mbps = (loaded / (1024 * 1024)) / secs;
      const p = total > 0 ? Math.min(100, Math.round((loaded / total) * 100)) : 0;
      fillEl.style.width = p + "%";
      statusEl.textContent = `${{fmt(loaded)}} / ${{fmt(total)}} (${{p}}%) • ${{mbps.toFixed(1)}} MB/s`;
    }}
    const blob = new Blob(chunks);
    const objUrl = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = objUrl;
    a.download = f.name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(objUrl), 30000);
    fillEl.style.width = "100%";
    btnEl.textContent = "Đã tải";
  }} catch (err) {{
    statusEl.textContent = "Tải lỗi: " + err;
    btnEl.textContent = "Thử lại";
  }} finally {{
    activeDownloads = Math.max(0, activeDownloads - 1);
    updateQueueStatus();
    btnEl.disabled = false;
  }}
}}

async function loadFiles() {{
  const root = document.getElementById("files");
  try {{
    const res = await fetch(`/api/files?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`, {{ headers: apiHeaders() }});
    if (res.status === 410) {{
      root.textContent = "Phiên Web Drop đã hết hạn (quá 10 phút).";
      return;
    }}
    const list = await res.json();
    if (!list.length) {{
      root.textContent = "PC chưa thêm tệp chia sẻ nào.";
      return;
    }}
    root.innerHTML = "";
    for (const f of list) {{
      const el = document.createElement("div");
      el.className = "item";
      const top = document.createElement("div");
      top.className = "row";
      const leftWrap = document.createElement("div");
      leftWrap.style.display = "flex";
      leftWrap.style.alignItems = "center";
      leftWrap.style.gap = "10px";
      leftWrap.style.minWidth = "0";
      leftWrap.style.flex = "1";
      if (f.is_image) {{
        const thumb = document.createElement("img");
        thumb.className = "thumb";
        thumb.alt = f.name;
        thumb.src = `/preview/${{f.index}}?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`;
        thumb.onerror = () => {{ thumb.style.display = "none"; }};
        leftWrap.appendChild(thumb);
      }}
      const info = document.createElement("div");
      info.style.minWidth = "0";
      const nm = document.createElement("div");
      nm.className = "name";
      nm.textContent = f.name;
      const sz = document.createElement("div");
      sz.className = "meta";
      sz.textContent = fmt(f.size);
      info.appendChild(nm); info.appendChild(sz);
      leftWrap.appendChild(info);
      const dlUrl = `/download/${{f.index}}?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`;
      top.appendChild(leftWrap);
      if (IS_IOS || (Number(f.size || 0) > MAX_BLOB_DOWNLOAD_BYTES)) {{
        const a = document.createElement("a");
        a.className = "dl";
        a.href = dlUrl;
        a.download = f.name;
        a.rel = "noopener";
        a.textContent = "Tải về";
        a.onclick = () => {{
          sz.textContent = fmt(f.size) + " • Đang tải qua trình duyệt...";
        }};
        top.appendChild(a);
        el.appendChild(top);
      }} else {{
        const btn = document.createElement("button");
        btn.className = "dl";
        btn.textContent = "Tải về";
        const bar = document.createElement("div");
        bar.className = "bar";
        bar.style.display = "none";
        const fill = document.createElement("div");
        fill.className = "fill";
        bar.appendChild(fill);
        btn.onclick = () => downloadWithProgress(f, btn, sz, fill, bar);
        top.appendChild(btn);
        el.appendChild(top); el.appendChild(bar);
      }}
      root.appendChild(el);
    }}
  }} catch {{
    root.textContent = "Không tải được danh sách tệp.";
  }}
}}

let latestPcClip = "";
async function loadClipboard() {{
  const msg = document.getElementById("clipMsg");
  try {{
    const res = await fetch(`/api/clipboard?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`, {{ headers: apiHeaders() }});
    if (!res.ok) return;
    const data = await res.json();
    latestPcClip = data.text || "";
    const input = document.getElementById("clipInput");
    if (!input.value && latestPcClip) input.value = latestPcClip;
    document.getElementById("rememberChk").checked = Boolean(data.remembered);
    document.getElementById("rememberNote").textContent = data.remembered
      ? "Đã ghi nhớ trình duyệt này trong 24h (lần sau quét QR sẽ tự duyệt)."
      : "";
    msg.textContent = latestPcClip
      ? `Clipboard PC hiện có ${{latestPcClip.length}} ký tự.`
      : "Clipboard PC đang trống.";
  }} catch {{}}
}}

async function copyFromPc() {{
  await loadClipboard();
  if (!latestPcClip) return;
  document.getElementById("clipInput").value = latestPcClip;
  try {{
    await navigator.clipboard.writeText(latestPcClip);
    document.getElementById("clipMsg").textContent = "Đã copy văn bản từ PC vào Clipboard điện thoại.";
  }} catch {{
    document.getElementById("clipMsg").textContent = "Đã nạp text từ PC vào ô bên trên (hãy bấm giữ để Copy).";
  }}
}}

async function pasteAndSendClipboard() {{
  const msg = document.getElementById("clipMsg");
  const input = document.getElementById("clipInput");
  if (!navigator.clipboard || !navigator.clipboard.readText) {{
    input.focus();
    msg.textContent = "Trình duyệt không hỗ trợ đọc Clipboard tự động — hãy bấm giữ vào ô trên rồi Dán.";
    return;
  }}
  try {{
    const text = await navigator.clipboard.readText();
    if (!text) {{
      msg.textContent = "Clipboard điện thoại đang trống.";
      return;
    }}
    input.value = text;
    await sendClipboardToPc();
  }} catch {{
    input.focus();
    msg.textContent = "Trình duyệt chặn đọc Clipboard tự động (hãy bật HTTPS trên PC hoặc Dán thủ công vào ô trên).";
  }}
}}

async function sendClipboardToPc() {{
  const text = document.getElementById("clipInput").value;
  const msg = document.getElementById("clipMsg");
  if (!text) {{ msg.textContent = "Hãy nhập hoặc dán văn bản trước."; return; }}
  try {{
    const res = await fetch(`/api/clipboard?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`, {{
      method: "POST",
      headers: apiHeaders({{ "Content-Type": "application/json" }}),
      body: JSON.stringify({{ text }})
    }});
    msg.textContent = res.ok ? "Đã gửi lên Clipboard PC thành công!" : "Gửi thất bại (" + res.status + ")";
  }} catch {{
    msg.textContent = "Mất kết nối khi gửi Clipboard.";
  }}
}}

document.getElementById("rememberChk").addEventListener("change", async (e) => {{
  const remember = e.target.checked;
  const note = document.getElementById("rememberNote");
  try {{
    const res = await fetch(`/api/remember?token=${{encodeURIComponent(TOKEN)}}&bid=${{encodeURIComponent(BID)}}`, {{
      method: "POST",
      headers: apiHeaders({{ "Content-Type": "application/json" }}),
      body: JSON.stringify({{ browser_id: BID, remember }})
    }});
    if (res.ok) {{
      note.textContent = remember
        ? "Đã ghi nhớ trình duyệt này trong 24h."
        : "Đã tắt ghi nhớ trình duyệt.";
    }}
  }} catch {{
    note.textContent = "Không lưu được trạng thái ghi nhớ.";
  }}
}});

loadFiles();
loadClipboard();
</script>
</body>
</html>"##,
        token = token,
        https_badge = https_badge,
        expires_at = expires_at
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[test]
    fn session_token_is_128_bit_hex_and_validates_strictly() {
        let tok = generate_session_token();
        assert_eq!(tok.len(), 32);
        assert!(tok.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(validate_token(Some(&tok), &tok));
        assert!(!validate_token(None, &tok));
        assert!(!validate_token(Some(""), &tok));
        assert!(!validate_token(Some("00000000000000000000000000000000"), &tok));
    }

    #[test]
    fn qr_svg_generation_produces_valid_svg() {
        let svg = generate_qr_svg("http://192.168.1.10:47823/?token=abcdef1234567890")
            .expect("should generate QR SVG");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
        assert!(svg.contains("<path") || svg.contains("<rect"));
    }

    #[tokio::test]
    async fn web_drop_anti_hijack_requires_device_approval_before_access() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_test_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let share_file = dir.join("pc_share.txt");
        fs::write(&share_file, b"Hello phone from PC!").unwrap();

        let uploaded_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let uploaded_flag_c = uploaded_flag.clone();
        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            dir.join("data"),
            dir.join("downloads"),
            false,
            vec![share_file.to_string_lossy().to_string()],
            "PC initial clip".to_string(),
            WEB_DROP_TTL_SECS,
            Arc::new(move |_hist, _notice| {
                uploaded_flag_c.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
            Arc::new(|_devs| {}),
            Arc::new(|_clip| {}),
            Arc::new(|| {}),
        )
        .await
        .expect("start web drop");

        let port = handle.info.port;
        let tok = handle.info.token.clone();

        // 1. Missing token -> 403 Forbidden
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(b"GET /api/files HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 403 Forbidden"));

        // 2. Valid token from UNAPPROVED device -> GET / serves waiting page, /api/files is 403
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET /?token={} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: Mozilla/5.0 (iPhone)\r\n\r\n",
            tok
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp);
        assert!(resp_str.starts_with("HTTP/1.1 200 OK"));
        assert!(resp_str.contains("Đang chờ xác nhận từ PC"));

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET /api/files?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            tok
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 403 Forbidden"));

        // 3. Approve device on PC -> download & streaming upload now succeed
        let devs = handle.set_device_approval("127.0.0.1", true);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].status, "approved");

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET /download/0?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            tok
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp);
        assert!(resp_str.starts_with("HTTP/1.1 200 OK"));
        assert!(resp_str.ends_with("Hello phone from PC!"));

        let body = b"Streaming mobile photo bytes 1234567890";
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "POST /upload?token={}&name=photo%201.jpg HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n",
            tok,
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        s.write_all(body).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));
        assert!(uploaded_flag.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            fs::read(dir.join("downloads").join("photo 1.jpg")).unwrap(),
            body
        );

        // 4. Deny device -> immediately blocked with 403
        handle.set_device_approval("127.0.0.1", false);
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET /api/files?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            tok
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 403 Forbidden"));

        handle.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn web_drop_session_returns_410_gone_when_expired() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_exp_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            dir.join("data"),
            dir.join("downloads"),
            false,
            vec![],
            String::new(),
            0, // already expired at creation
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
        .await
        .expect("start expired web drop");

        let mut s = TcpStream::connect(("127.0.0.1", handle.info.port))
            .await
            .unwrap();
        let req = format!(
            "GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            handle.info.token
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 410 Gone"));

        handle.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn web_drop_pwa_two_way_clipboard_and_remember_24h() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_pwa_{}", Uuid::new_v4()));
        let data_dir = dir.join("data");
        fs::create_dir_all(&data_dir).unwrap();

        let received_clip = Arc::new(RwLock::new(String::new()));
        let received_clip_c = received_clip.clone();

        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            data_dir.clone(),
            dir.join("downloads"),
            false,
            vec![],
            "From PC".to_string(),
            WEB_DROP_TTL_SECS,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(move |txt| {
                *received_clip_c.write().unwrap() = txt;
            }),
            Arc::new(|| {}),
        )
        .await
        .expect("start pwa web drop");

        let port = handle.info.port;
        let tok = handle.info.token.clone();

        // Approve device then remember browser_id for 24h
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!("GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok);
        s.write_all(req.as_bytes()).await.unwrap();
        let mut _dump = Vec::new();
        s.read_to_end(&mut _dump).await.unwrap();
        handle.set_device_approval("127.0.0.1", true);

        let bid = "phone-browser-uuid-123";
        let rem_body = format!(r#"{{"browser_id":"{}","remember":true}}"#, bid);
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "POST /api/remember?token={} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            tok,
            rem_body.len(),
            rem_body
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).contains(r#""remembered":true"#));
        assert_eq!(load_remembered_devices(&data_dir).len(), 1);

        // PWA manifest & 2-way clipboard exchange
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET /manifest.webmanifest?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            tok
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).contains("LjruiDrop Web Drop"));

        let clip_body = r#"{"text":"Hello from iPhone"}"#;
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "POST /api/clipboard?token={} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            tok,
            clip_body.len(),
            clip_body
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));
        assert_eq!(*received_clip.read().unwrap(), "Hello from iPhone");

        handle.shutdown();

        // New session auto-approves the remembered browser_id immediately
        let handle2 = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            data_dir.clone(),
            dir.join("downloads"),
            false,
            vec![],
            String::new(),
            WEB_DROP_TTL_SECS,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
        .await
        .unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", handle2.info.port))
            .await
            .unwrap();
        let req = format!(
            "GET /api/files?token={}&bid={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            handle2.info.token, bid
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));

        handle2.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn web_drop_https_and_share_target_multipart_saves_files_and_text() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_share_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let uploaded_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let uploaded_flag_c = uploaded_flag.clone();
        let received_clip = Arc::new(RwLock::new(String::new()));
        let received_clip_c = received_clip.clone();

        // Check HTTPS URL & cert generation
        let https_handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            true,
            dir.join("data_tls"),
            dir.join("downloads_tls"),
            false,
            vec![],
            String::new(),
            WEB_DROP_TTL_SECS,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
        .await
        .expect("start HTTPS web drop");
        assert!(https_handle.info.is_https);
        assert!(https_handle.info.url.starts_with("https://127.0.0.1:"));
        https_handle.shutdown();

        // Check Share Target multipart upload & manifest
        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            dir.join("data"),
            dir.join("downloads"),
            false,
            vec![],
            String::new(),
            WEB_DROP_TTL_SECS,
            Arc::new(move |_, _| {
                uploaded_flag_c.store(true, std::sync::atomic::Ordering::SeqCst);
            }),
            Arc::new(|_| {}),
            Arc::new(move |txt| {
                *received_clip_c.write().unwrap() = txt;
            }),
            Arc::new(|| {}),
        )
        .await
        .unwrap();

        let port = handle.info.port;
        let tok = handle.info.token.clone();

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes())
            .await
            .unwrap();
        let mut _dump = Vec::new();
        s.read_to_end(&mut _dump).await.unwrap();
        handle.set_device_approval("127.0.0.1", true);

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(
            format!(
                "GET /manifest.webmanifest?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
                tok
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut man_resp = Vec::new();
        s.read_to_end(&mut man_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&man_resp).contains("share_target"));

        let boundary = "----LjruiDropBoundary123";
        let multipart_body = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"url\"\r\n\r\nhttps://example.com/shared\r\n--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"shared_note.txt\"\r\nContent-Type: text/plain\r\n\r\nHello from mobile Share sheet!\r\n--{b}--\r\n",
            b = boundary
        );
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "POST /share-target?token={} HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; boundary={}\r\nContent-Length: {}\r\n\r\n{}",
            tok,
            boundary,
            multipart_body.len(),
            multipart_body
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).await.unwrap();
        assert!(String::from_utf8_lossy(&resp).starts_with("HTTP/1.1 200 OK"));
        assert!(uploaded_flag.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            fs::read(dir.join("downloads").join("shared_note.txt")).unwrap(),
            b"Hello from mobile Share sheet!"
        );
        assert_eq!(*received_clip.read().unwrap(), "https://example.com/shared");

        handle.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn web_drop_serves_image_preview_and_countdown_timer() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_prev_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let img_path = dir.join("sample.png");
        // Minimal valid 1x1 PNG bytes
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        fs::write(&img_path, png_bytes).unwrap();

        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            dir.join("data"),
            dir.join("downloads"),
            false,
            vec![img_path.to_string_lossy().to_string()],
            String::new(),
            WEB_DROP_TTL_SECS,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
        .await
        .unwrap();

        let port = handle.info.port;
        let tok = handle.info.token.clone();

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes())
            .await
            .unwrap();
        let mut _dump = Vec::new();
        s.read_to_end(&mut _dump).await.unwrap();
        handle.set_device_approval("127.0.0.1", true);

        // Mobile HTML contains countdown & queue status
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes())
            .await
            .unwrap();
        let mut page = Vec::new();
        s.read_to_end(&mut page).await.unwrap();
        let page_str = String::from_utf8_lossy(&page);
        assert!(page_str.contains("sessionTimer"));
        assert!(page_str.contains("queueStatus"));

        // /api/files marks image as is_image=true and /preview/0 serves image/png
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(
            format!("GET /api/files?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes(),
        )
        .await
        .unwrap();
        let mut files_resp = Vec::new();
        s.read_to_end(&mut files_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&files_resp).contains(r#""is_image":true"#));

        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(
            format!("GET /preview/0?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes(),
        )
        .await
        .unwrap();
        let mut prev_resp = Vec::new();
        s.read_to_end(&mut prev_resp).await.unwrap();
        assert!(String::from_utf8_lossy(&prev_resp).contains("Content-Type: image/png"));

        handle.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn web_drop_download_supports_head_range_and_utf8_filename() {
        let dir = std::env::temp_dir().join(format!("ljruidrop_webdrop_range_{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("tài liệu 1.mp4");
        fs::write(&file_path, b"0123456789").unwrap();

        let handle = start_web_drop_server(
            "127.0.0.1".to_string(),
            0,
            false,
            dir.join("data"),
            dir.join("downloads"),
            false,
            vec![file_path.to_string_lossy().to_string()],
            String::new(),
            WEB_DROP_TTL_SECS,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| {}),
        )
        .await
        .unwrap();

        let port = handle.info.port;
        let tok = handle.info.token.clone();

        // Approve device first
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok).as_bytes())
            .await
            .unwrap();
        let mut _dump = Vec::new();
        s.read_to_end(&mut _dump).await.unwrap();
        handle.set_device_approval("127.0.0.1", true);

        // 1. HEAD /download/0 -> 200 OK, Content-Length: 10, UTF-8 Content-Disposition, empty body
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(
            format!("HEAD /download/0?token={} HTTP/1.1\r\nHost: localhost\r\n\r\n", tok)
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut head_resp = Vec::new();
        s.read_to_end(&mut head_resp).await.unwrap();
        let hdr_end = find_header_end(&head_resp).expect("header end");
        let head_str = String::from_utf8_lossy(&head_resp[..hdr_end]);
        assert!(head_str.starts_with("HTTP/1.1 200 OK"));
        assert!(head_str.contains("Content-Length: 10"));
        assert!(head_str.contains("Accept-Ranges: bytes"));
        assert!(head_str.contains("filename*=UTF-8''t%C3%A0i%20li%E1%BB%87u%201.mp4"));
        assert!(head_resp[hdr_end + 4..].is_empty());

        // 2. GET /download/0 with Range: bytes=0-3 -> 206 Partial Content, 4 bytes
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(
            format!(
                "GET /download/0?token={} HTTP/1.1\r\nHost: localhost\r\nRange: bytes=0-3\r\n\r\n",
                tok
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut range_resp = Vec::new();
        s.read_to_end(&mut range_resp).await.unwrap();
        let hdr_end = find_header_end(&range_resp).expect("header end");
        let hdr_str = String::from_utf8_lossy(&range_resp[..hdr_end]);
        assert!(hdr_str.starts_with("HTTP/1.1 206 Partial Content"));
        assert!(hdr_str.contains("Content-Range: bytes 0-3/10"));
        assert!(hdr_str.contains("Content-Length: 4"));
        assert_eq!(&range_resp[hdr_end + 4..], b"0123");

        // 3. Suffix & open-ended ranges + 416 out-of-range
        for (hdr_val, expected_status, expected_range, expected_body) in [
            ("bytes=8-", "HTTP/1.1 206 Partial Content", "Content-Range: bytes 8-9/10", &b"89"[..]),
            ("bytes=-3", "HTTP/1.1 206 Partial Content", "Content-Range: bytes 7-9/10", &b"789"[..]),
            ("bytes=99-", "HTTP/1.1 416 Range Not Satisfiable", "Content-Range: bytes */10", &b""[..]),
        ] {
            let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            s.write_all(
                format!(
                    "GET /download/0?token={} HTTP/1.1\r\nHost: localhost\r\nRange: {}\r\n\r\n",
                    tok, hdr_val
                )
                .as_bytes(),
            )
            .await
            .unwrap();
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).await.unwrap();
            let end = find_header_end(&resp).expect("header end");
            let hdr = String::from_utf8_lossy(&resp[..end]);
            assert!(hdr.starts_with(expected_status), "hdr: {hdr}");
            assert!(hdr.contains(expected_range), "hdr: {hdr}");
            assert_eq!(&resp[end + 4..], expected_body);
        }

        handle.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
