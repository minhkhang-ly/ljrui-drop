use crate::discovery::{now_unix, spawn_discovery, PeerInfo, PeerRegistry, RecentPeersStore};
use crate::pairing::{TrustedPeer, TrustedPeerStore};
use crate::protocol::{
    should_bypass_lz4, ChunkFrame, DeltaBlockHash, EncryptedStream, FileOffer, Frame, WireMessage,
    CHUNK_SIZE, DEFAULT_PARALLEL_STREAMS, DELTA_SYNC_THRESHOLD, MAX_CLIPBOARD_BYTES,
    MAX_PARALLEL_STREAMS, PARALLEL_THRESHOLD, SMALL_FILE_PRIORITY_BYTES,
};
use crate::sanitize::{sanitize_relative_path, unique_dest_path};
use crate::TransferError;
use core_crypto::{DeviceIdentity, EMBEDDED_NETWORK_PSK};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, oneshot, watch, Mutex, Notify};
use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Send,
    Receive,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Pending,
    InProgress,
    Paused,
    Completed,
    Failed,
    Cancelled,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferProgressEvent {
    pub transfer_id: String,
    pub direction: TransferDirection,
    pub peer_id: String,
    pub peer_name: String,
    pub file_name: String,
    pub file_count: usize,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_mbps: f64,
    pub eta_secs: u64,
    pub status: TransferStatus,
    pub error: Option<String>,
    pub is_clipboard: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferHistoryItem {
    pub id: String,
    pub direction: TransferDirection,
    pub peer_name: String,
    pub file_name: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub avg_speed_mbps: f64,
    pub verified_blake3: bool,
    pub status: TransferStatus,
    pub timestamp: u64,
    pub saved_paths: Vec<String>,
    pub is_clipboard: bool,
    #[serde(default)]
    pub quick_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingOfferEvent {
    pub transfer_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub files: Vec<FileOffer>,
    pub total_bytes: u64,
    pub is_clipboard: bool,
    pub clipboard_mime: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SecurityShieldStats {
    pub dropped_udp: u64,
    pub rejected_tcp: u64,
    pub total_blocked: u64,
    pub last_blocked_ip: Option<String>,
    pub last_blocked_at: Option<u64>,
}

struct SecurityShield {
    dropped_udp: AtomicU64,
    rejected_tcp: AtomicU64,
    last_blocked: RwLock<(Option<String>, Option<u64>)>,
}

impl SecurityShield {
    fn new() -> Self {
        Self {
            dropped_udp: AtomicU64::new(0),
            rejected_tcp: AtomicU64::new(0),
            last_blocked: RwLock::new((None, None)),
        }
    }

    fn record_udp_drop(&self, ip: IpAddr) -> SecurityShieldStats {
        let udp = self.dropped_udp.fetch_add(1, Ordering::Relaxed) + 1;
        let tcp = self.rejected_tcp.load(Ordering::Relaxed);
        let now = now_unix();
        let ip_s = ip.to_string();
        *self.last_blocked.write().unwrap() = (Some(ip_s.clone()), Some(now));
        SecurityShieldStats {
            dropped_udp: udp,
            rejected_tcp: tcp,
            total_blocked: udp + tcp,
            last_blocked_ip: Some(ip_s),
            last_blocked_at: Some(now),
        }
    }

    fn record_tcp_reject(&self, ip: IpAddr) -> SecurityShieldStats {
        let tcp = self.rejected_tcp.fetch_add(1, Ordering::Relaxed) + 1;
        let udp = self.dropped_udp.load(Ordering::Relaxed);
        let now = now_unix();
        let ip_s = ip.to_string();
        *self.last_blocked.write().unwrap() = (Some(ip_s.clone()), Some(now));
        SecurityShieldStats {
            dropped_udp: udp,
            rejected_tcp: tcp,
            total_blocked: udp + tcp,
            last_blocked_ip: Some(ip_s),
            last_blocked_at: Some(now),
        }
    }

    fn snapshot(&self) -> SecurityShieldStats {
        let udp = self.dropped_udp.load(Ordering::Relaxed);
        let tcp = self.rejected_tcp.load(Ordering::Relaxed);
        let (last_ip, last_at) = self.last_blocked.read().unwrap().clone();
        SecurityShieldStats {
            dropped_udp: udp,
            rejected_tcp: tcp,
            total_blocked: udp + tcp,
            last_blocked_ip: last_ip,
            last_blocked_at: last_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload")]
pub enum TransferEvent {
    PeersUpdated(Vec<PeerInfo>),
    SecurityShieldUpdated(SecurityShieldStats),
    PairingPinDisplay {
        peer_id: String,
        peer_name: String,
        pin: String,
    },
    PairingPinRequired {
        peer_id: String,
        peer_name: String,
    },
    PeerPaired {
        peer_id: String,
        peer_name: String,
    },
    IncomingOffer(IncomingOfferEvent),
    TransferProgress(TransferProgressEvent),
    ClipboardReceived {
        transfer_id: String,
        peer_id: String,
        peer_name: String,
        mime: String,
        data: Vec<u8>,
    },
    QuickTextReceived {
        transfer_id: String,
        peer_id: String,
        peer_name: String,
        text: String,
        timestamp: u64,
    },
    AppUpdateReady {
        peer_name: String,
        version: String,
        staged_path: String,
        sha256: String,
    },
    SyncFileReceived {
        pair_id: String,
        peer_id: String,
        rel_path: String,
        saved_path: String,
        #[serde(default)]
        delta_saved_bytes: u64,
    },
    SmartRuleAutoCopy {
        file_name: String,
        text: String,
    },
    TransferHistoryRecorded(TransferHistoryItem),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmartRuleConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(default)]
    pub extension_filter: String,
    #[serde(default)]
    pub min_size_mb: Option<u64>,
    #[serde(default)]
    pub max_size_mb: Option<u64>,
    pub action: String, // "skip" | "route_dir" | "auto_copy_text"
    #[serde(default)]
    pub target_dir: String,
}

pub fn matches_extension_filter(file_name: &str, filter: &str) -> bool {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower_name = Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name)
        .to_ascii_lowercase();
    for raw_tok in trimmed.split([',', ';']) {
        let tok = raw_tok.trim().trim_start_matches('*').to_ascii_lowercase();
        if tok.is_empty() {
            continue;
        }
        let suffix = if tok.starts_with('.') {
            tok
        } else {
            format!(".{}", tok)
        };
        if lower_name.ends_with(&suffix) {
            return true;
        }
    }
    false
}

pub fn matches_size_bounds(size_bytes: u64, min_mb: Option<u64>, max_mb: Option<u64>) -> bool {
    if let Some(min) = min_mb {
        if size_bytes < min.saturating_mul(1024 * 1024) {
            return false;
        }
    }
    if let Some(max) = max_mb {
        if size_bytes > max.saturating_mul(1024 * 1024) {
            return false;
        }
    }
    true
}

pub fn evaluate_smart_rule<'a>(
    rules: &'a [SmartRuleConfig],
    file_name: &str,
    size_bytes: u64,
) -> Option<&'a SmartRuleConfig> {
    rules.iter().find(|r| {
        r.enabled
            && matches_extension_filter(file_name, &r.extension_filter)
            && matches_size_bounds(size_bytes, r.min_size_mb, r.max_size_mb)
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanBenchmarkReport {
    pub peer_id: String,
    pub peer_name: String,
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub throughput_mb_s: f64,
    pub throughput_mbps: f64,
    pub bytes_sent: u64,
    pub duration_ms: u64,
    pub streams_used: u8,
    pub diagnosis: String,
}

pub trait SyncTargetHandler: Send + Sync {
    fn resolve_dest_path(
        &self,
        pair_id: &str,
        peer_id: &str,
        rel_path: &str,
        base_hash_hex: Option<&str>,
    ) -> Option<PathBuf>;
    fn on_sync_file_received(
        &self,
        pair_id: &str,
        rel_path: &str,
        dest_path: &Path,
        blake3_hash: [u8; 32],
        delta_saved_bytes: u64,
    );
    fn on_sync_conflict(&self, _pair_id: &str, _rel_path: &str, _backup_path: &Path) {}
    fn on_sync_delete_received(&self, _pair_id: &str, _peer_id: &str, _rel_path: &str) {}
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub device_name: String,
    pub app_data_dir: PathBuf,
    pub download_dir: PathBuf,
    pub udp_port: u16,
    pub tcp_port: u16,
    pub psk: [u8; 32],
    pub auto_trust_psk_peers: bool,
    pub auto_accept: bool,
    pub enable_discovery: bool,
    pub max_bandwidth_mbps: u64,
    pub organize_by_date: bool,
}

impl EngineConfig {
    pub fn new(device_name: String, app_data_dir: PathBuf, download_dir: PathBuf) -> Self {
        Self {
            device_name,
            app_data_dir,
            download_dir,
            udp_port: crate::DEFAULT_DISCOVERY_PORT,
            tcp_port: crate::DEFAULT_TRANSFER_PORT,
            psk: EMBEDDED_NETWORK_PSK,
            auto_trust_psk_peers: true,
            auto_accept: true,
            enable_discovery: true,
            max_bandwidth_mbps: 0,
            organize_by_date: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResumeMeta {
    #[serde(default)]
    file_name: String,
    file_size: u64,
    chunk_size: u32,
    completed_chunks: Vec<u32>,
    #[serde(default)]
    chunk_blake3: HashMap<u32, String>,
    #[serde(default)]
    updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncompleteTransferInfo {
    pub checkpoint_path: String,
    pub part_path: String,
    pub file_name: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub completed_chunks: usize,
    pub total_chunks: u32,
    pub percent: f64,
    pub updated_at: u64,
}

struct SpeedTracker {
    started_at: Instant,
    samples: VecDeque<(Instant, u64)>,
    total_bytes: u64,
    transferred: u64,
    last_emit: Instant,
}

impl SpeedTracker {
    fn new(total_bytes: u64, initial_bytes: u64) -> Self {
        let now = Instant::now();
        Self {
            started_at: now,
            samples: VecDeque::new(),
            total_bytes,
            transferred: initial_bytes,
            last_emit: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
        }
    }

    fn record(&mut self, bytes: u64) {
        let now = Instant::now();
        self.transferred = (self.transferred + bytes).min(self.total_bytes);
        self.samples.push_back((now, bytes));
        let cutoff = now - Duration::from_millis(500);
        while let Some((ts, _)) = self.samples.front() {
            if *ts < cutoff {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    fn speed_mbps(&self) -> f64 {
        let now = Instant::now();
        let window_bytes: u64 = self.samples.iter().map(|(_, b)| *b).sum();
        if window_bytes == 0 {
            return 0.0;
        }
        let earliest = self.samples.front().map(|(t, _)| *t).unwrap_or(now);
        let secs = now.duration_since(earliest).as_secs_f64().max(0.1);
        (window_bytes as f64 / (1024.0 * 1024.0)) / secs
    }

    fn avg_speed_mbps(&self) -> f64 {
        let secs = self.started_at.elapsed().as_secs_f64().max(0.05);
        (self.transferred as f64 / (1024.0 * 1024.0)) / secs
    }

    fn percent(&self) -> f64 {
        if self.total_bytes == 0 {
            100.0
        } else {
            ((self.transferred as f64 / self.total_bytes as f64) * 100.0).min(100.0)
        }
    }

    fn eta_secs(&self) -> u64 {
        let speed_bytes = self.speed_mbps() * 1024.0 * 1024.0;
        if speed_bytes <= 1.0 || self.transferred >= self.total_bytes {
            return 0;
        }
        ((self.total_bytes - self.transferred) as f64 / speed_bytes).ceil() as u64
    }

    fn should_emit(&mut self) -> bool {
        if self.last_emit.elapsed() >= Duration::from_millis(120) {
            self.last_emit = Instant::now();
            true
        } else {
            false
        }
    }
}

struct FileReceiveTarget {
    file_name: String,
    rel_path: PathBuf,
    sync_dest: Option<PathBuf>,
    route_dir: Option<PathBuf>,
    auto_copy_text: bool,
    delta_saved_bytes: u64,
    part_path: PathBuf,
    meta_path: PathBuf,
    legacy_meta_path: PathBuf,
    size: u64,
    total_chunks: u32,
    skipped: bool,
    received_chunks: HashSet<u32>,
    chunk_blake3: HashMap<u32, String>,
}

struct ReceiveSessionInner {
    files: Vec<FileReceiveTarget>,
    clipboard_buf: Option<Vec<u8>>,
    remaining_chunks: usize,
    speed: SpeedTracker,
    finalized: bool,
    failed: Option<String>,
}

const MAX_QUICK_TEXT_BYTES: usize = 1024 * 1024; // 1 MB safety cap

struct ActiveTransferControl {
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    pause_notify: Arc<Notify>,
    last_progress: Mutex<Option<TransferProgressEvent>>,
}

impl ActiveTransferControl {
    fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            pause_notify: Arc::new(Notify::new()),
            last_progress: Mutex::new(None),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    async fn wait_if_paused(&self) -> Result<(), TransferError> {
        while self.paused.load(Ordering::SeqCst) {
            if self.is_cancelled() {
                return Err(TransferError::Cancelled);
            }
            self.pause_notify.notified().await;
        }
        if self.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        Ok(())
    }

    async fn record_progress(&self, ev: &TransferProgressEvent) {
        *self.last_progress.lock().await = Some(ev.clone());
    }
}

/// Token-bucket pacer shared across parallel streams of a transfer to enforce MB/s bandwidth cap.
struct BandwidthPacer {
    next_slot: Mutex<Instant>,
}

impl BandwidthPacer {
    fn new() -> Self {
        Self {
            next_slot: Mutex::new(Instant::now()),
        }
    }

    async fn throttle(
        &self,
        bytes: u64,
        limit_mbps: u64,
        control: &ActiveTransferControl,
    ) -> Result<(), TransferError> {
        if limit_mbps == 0 || bytes == 0 {
            return Ok(());
        }
        let dur = Duration::from_secs_f64(bytes as f64 / (limit_mbps as f64 * 1024.0 * 1024.0));
        let wait_until = {
            let mut guard = self.next_slot.lock().await;
            let now = Instant::now();
            let slot = (*guard).max(now);
            *guard = slot + dur;
            slot
        };
        let now = Instant::now();
        if wait_until > now {
            tokio::select! {
                _ = tokio::time::sleep(wait_until - now) => {}
                _ = control.pause_notify.notified() => {}
            }
        }
        if control.is_cancelled() {
            return Err(TransferError::Cancelled);
        }
        Ok(())
    }
}

struct UpdateOfferMeta {
    version: String,
    sha256: String,
}

#[derive(Debug, Clone)]
pub struct OfferDecision {
    pub accept: bool,
    pub skipped_file_indices: Vec<u32>,
}

struct ReceiveSessionState {
    transfer_id: String,
    session_token: String,
    sender_pubkey: [u8; 32],
    peer_id: String,
    peer_name: String,
    chunk_size: u32,
    is_clipboard: bool,
    is_app_update: bool,
    update_sha256: Option<String>,
    sync_pair_id: Option<String>,
    sync_base_hash: Option<String>,
    display_name: String,
    file_count: usize,
    total_bytes: u64,
    download_dir: PathBuf,
    control: Arc<ActiveTransferControl>,
    done_notify: Notify,
    inner: Mutex<ReceiveSessionInner>,
}

struct EngineInner {
    device_name: String,
    app_data_dir: PathBuf,
    identity: DeviceIdentity,
    psk: Arc<RwLock<[u8; 32]>>,
    auto_trust_psk_peers: Arc<AtomicBool>,
    trusted: TrustedPeerStore,
    peers: PeerRegistry,
    recent_peers: RecentPeersStore,
    rescan_notify: Arc<Notify>,
    download_dir: RwLock<PathBuf>,
    auto_accept: AtomicBool,
    max_bandwidth_mbps: Arc<AtomicU64>,
    preferred_parallel_streams: AtomicU8,
    organize_by_date: AtomicBool,
    security_shield: Arc<SecurityShield>,
    sync_handler: RwLock<Option<Arc<dyn SyncTargetHandler>>>,
    smart_rules: RwLock<Vec<SmartRuleConfig>>,
    events: broadcast::Sender<TransferEvent>,
    pending_offers: Mutex<HashMap<String, oneshot::Sender<OfferDecision>>>,
    active_receives: Mutex<HashMap<String, Arc<ReceiveSessionState>>>,
    active_controls: Mutex<HashMap<String, Arc<ActiveTransferControl>>>,
    tcp_port: u16,
    shutdown_tx: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct TransferEngine {
    inner: Arc<EngineInner>,
}

impl TransferEngine {
    pub async fn start(config: EngineConfig) -> Result<Self, TransferError> {
        fs::create_dir_all(&config.app_data_dir)?;
        fs::create_dir_all(&config.download_dir)?;

        let identity_path = config.app_data_dir.join("device_identity.key");
        let identity = DeviceIdentity::load_or_create(&identity_path)
            .map_err(|e| TransferError::Protocol(e.to_string()))?;

        let trusted_path = config.app_data_dir.join("trusted_peers.json");
        let trusted = TrustedPeerStore::load(&trusted_path);
        let auto_trust_psk_peers = Arc::new(AtomicBool::new(config.auto_trust_psk_peers));
        let psk = Arc::new(RwLock::new(config.psk));
        let peers = PeerRegistry::new(trusted.clone(), auto_trust_psk_peers.clone());
        let recent_peers = RecentPeersStore::load(&config.app_data_dir.join("recent_peers.json"));
        let rescan_notify = Arc::new(Notify::new());

        let bind_addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, config.tcp_port));
        let listener = TcpListener::bind(bind_addr).await?;
        let actual_tcp_port = listener.local_addr()?.port();

        let (events, _) = broadcast::channel(256);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let security_shield = Arc::new(SecurityShield::new());

        let engine = Self {
            inner: Arc::new(EngineInner {
                device_name: config.device_name.clone(),
                app_data_dir: config.app_data_dir.clone(),
                identity: identity.clone(),
                psk: psk.clone(),
                auto_trust_psk_peers,
                trusted,
                peers: peers.clone(),
                recent_peers: recent_peers.clone(),
                rescan_notify: rescan_notify.clone(),
                download_dir: RwLock::new(config.download_dir.clone()),
                auto_accept: AtomicBool::new(config.auto_accept),
                max_bandwidth_mbps: Arc::new(AtomicU64::new(config.max_bandwidth_mbps)),
                preferred_parallel_streams: AtomicU8::new(DEFAULT_PARALLEL_STREAMS),
                organize_by_date: AtomicBool::new(config.organize_by_date),
                security_shield: security_shield.clone(),
                sync_handler: RwLock::new(None),
                smart_rules: RwLock::new(Vec::new()),
                events: events.clone(),
                pending_offers: Mutex::new(HashMap::new()),
                active_receives: Mutex::new(HashMap::new()),
                active_controls: Mutex::new(HashMap::new()),
                tcp_port: actual_tcp_port,
                shutdown_tx,
            }),
        };

        // Auto-cleanup stale .ljruidrop.part / .ljruidrop.meta files older than 7 days
        let cleanup_dir = config.download_dir;
        tokio::task::spawn_blocking(move || {
            let removed = cleanup_stale_part_files(&cleanup_dir, 7);
            if removed > 0 {
                tracing::info!("Cleaned up {} stale .part/.meta files", removed);
            }
        });

        if config.enable_discovery {
            let ev_tx = events.clone();
            let cb = Arc::new(move |list: Vec<PeerInfo>| {
                let _ = ev_tx.send(TransferEvent::PeersUpdated(list));
            });
            let ev_tx_drop = events.clone();
            let shield = security_shield.clone();
            let on_drop = Arc::new(move |ip: IpAddr| {
                let stats = shield.record_udp_drop(ip);
                let _ = ev_tx_drop.send(TransferEvent::SecurityShieldUpdated(stats));
            });
            if let Err(err) = spawn_discovery(
                config.udp_port,
                actual_tcp_port,
                config.device_name,
                identity,
                psk,
                peers,
                recent_peers,
                rescan_notify,
                cb,
                on_drop,
                shutdown_rx.clone(),
            ) {
                tracing::warn!("Stealth UDP discovery failed to bind: {}", err);
            }
        }

        // Spawn TCP listener loop
        let engine_clone = engine.clone();
        let mut rx_shutdown = shutdown_rx;
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = rx_shutdown.changed() => {
                        if *rx_shutdown.borrow() { break; }
                    }
                    accept_res = listener.accept() => {
                        if let Ok((stream, addr)) = accept_res {
                            let eng = engine_clone.clone();
                            tokio::spawn(async move {
                                if let Err(err) = eng.handle_incoming_connection(stream, addr).await {
                                    tracing::debug!("incoming TCP connection closed: {}", err);
                                }
                            });
                        }
                    }
                }
            }
        });

        Ok(engine)
    }

    pub fn shutdown(&self) {
        let _ = self.inner.shutdown_tx.send(true);
    }

    pub fn tcp_port(&self) -> u16 {
        self.inner.tcp_port
    }

    pub fn device_id(&self) -> String {
        self.inner.identity.device_id()
    }

    pub fn device_name(&self) -> &str {
        &self.inner.device_name
    }

    pub fn public_key_hex(&self) -> String {
        self.inner.identity.public_key_hex()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TransferEvent> {
        self.inner.events.subscribe()
    }

    pub fn list_peers(&self) -> Vec<PeerInfo> {
        self.inner.peers.list()
    }

    pub fn security_shield_stats(&self) -> SecurityShieldStats {
        self.inner.security_shield.snapshot()
    }

    pub fn register_direct_peer(&self, peer: PeerInfo) {
        self.inner.peers.register_direct(peer);
        let _ = self
            .inner
            .events
            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
    }

    pub fn trigger_rescan(&self) {
        self.inner.rescan_notify.notify_one();
    }

    /// Directly connects to `ip` or `ip:port` via PSK-authenticated TCP Ping/Pong,
    /// verifies the remote device identity, persists the IP in `recent_peers.json`,
    /// and registers the peer immediately without waiting for UDP broadcast.
    pub async fn connect_direct_ip(&self, ip_input: &str) -> Result<PeerInfo, TransferError> {
        let trimmed = ip_input.trim();
        if trimmed.is_empty() {
            return Err(TransferError::Protocol("Vui lòng nhập địa chỉ IP".to_string()));
        }

        let target_addr = SocketAddr::from_str(trimmed)
            .or_else(|_| {
                IpAddr::from_str(trimmed)
                    .map(|ip| SocketAddr::new(ip, crate::DEFAULT_TRANSFER_PORT))
            })
            .map_err(|_| {
                TransferError::Protocol(format!(
                    "Địa chỉ IP không hợp lệ: '{}' (ví dụ: 192.168.1.15)",
                    trimmed
                ))
            })?;

        let stream = tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(target_addr))
            .await
            .map_err(|_| {
                TransferError::Protocol(format!(
                    "Hết thời gian kết nối tới {} (kiểm tra IP hoặc Windows Firewall)",
                    target_addr
                ))
            })??;

        let current_psk = self.current_psk();
        let mut conn = tokio::time::timeout(
            Duration::from_secs(4),
            EncryptedStream::connect_and_handshake(stream, &self.inner.identity, &current_psk),
        )
        .await
        .map_err(|_| TransferError::Protocol("Hết thời gian bắt tay bảo mật PSK".to_string()))??;

        conn.send_control(&WireMessage::Ping {
            device_id: self.device_id(),
            device_name: self.inner.device_name.clone(),
            tcp_port: self.inner.tcp_port,
        })
        .await?;

        let resp = tokio::time::timeout(Duration::from_secs(4), conn.recv_frame())
            .await
            .map_err(|_| TransferError::Protocol("Không nhận được phản hồi Pong từ máy đích".to_string()))??;

        let Frame::Control(WireMessage::Pong {
            device_id,
            device_name,
            tcp_port,
        }) = resp
        else {
            return Err(TransferError::Protocol(
                "Phản hồi không hợp lệ khi kết nối trực tiếp bằng IP".to_string(),
            ));
        };

        if core_crypto::device_id_from_pubkey(&conn.peer_pubkey) != device_id {
            return Err(TransferError::Protocol(
                "Khóa danh tính Ed25519 của thiết bị đích không khớp".to_string(),
            ));
        }
        if device_id == self.device_id() {
            return Err(TransferError::Protocol(
                "Đây là địa chỉ IP của chính máy này".to_string(),
            ));
        }

        let pubkey_hex = hex::encode(conn.peer_pubkey);
        let is_trusted = self.inner.auto_trust_psk_peers.load(Ordering::Relaxed)
            || self.inner.trusted.is_trusted(&device_id, &pubkey_hex);
        let trusted_rule = self.inner.trusted.get_peer(&device_id);
        let peer = PeerInfo {
            device_id,
            device_name,
            identity_pubkey_hex: pubkey_hex,
            ip: target_addr.ip().to_string(),
            tcp_port,
            is_trusted,
            last_seen: now_unix(),
            online: true,
            alias: trusted_rule.as_ref().and_then(|r| r.alias.clone()),
            pinned: trusted_rule.map(|r| r.pinned).unwrap_or(false),
        };

        self.inner.recent_peers.record(target_addr.ip());
        self.register_direct_peer(peer.clone());
        self.trigger_rescan();
        Ok(peer)
    }

    pub fn set_auto_accept(&self, enabled: bool) {
        self.inner.auto_accept.store(enabled, Ordering::Relaxed);
    }

    pub fn is_auto_accept(&self) -> bool {
        self.inner.auto_accept.load(Ordering::Relaxed)
    }

    pub fn set_max_bandwidth_mbps(&self, mbps: u64) {
        self.inner.max_bandwidth_mbps.store(mbps, Ordering::Relaxed);
    }

    pub fn max_bandwidth_mbps(&self) -> u64 {
        self.inner.max_bandwidth_mbps.load(Ordering::Relaxed)
    }

    pub fn preferred_parallel_streams(&self) -> u8 {
        self.inner
            .preferred_parallel_streams
            .load(Ordering::Relaxed)
            .clamp(2, MAX_PARALLEL_STREAMS as u8)
    }

    pub fn set_preferred_parallel_streams(&self, streams: u8) {
        let clamped = streams.clamp(2, MAX_PARALLEL_STREAMS as u8);
        self.inner
            .preferred_parallel_streams
            .store(clamped, Ordering::Relaxed);
    }

    /// Adapts parallel TCP stream count (2..=8) based on reported LAN link speed and medium.
    pub fn adapt_parallel_streams_from_link(&self, link_speed_mbps: u64, is_wifi: bool) -> u8 {
        let target = if is_wifi && link_speed_mbps > 0 && link_speed_mbps < 150 {
            2
        } else if link_speed_mbps >= 2500 {
            8
        } else if link_speed_mbps >= 1000 {
            6
        } else {
            4
        };
        self.set_preferred_parallel_streams(target);
        self.preferred_parallel_streams()
    }

    /// Adapts parallel TCP stream count (2..=8) from measured LAN benchmark throughput.
    pub fn adapt_parallel_streams_from_benchmark(&self, throughput_mb_s: f64) -> u8 {
        let target = if throughput_mb_s >= 180.0 {
            8
        } else if throughput_mb_s > 80.0 {
            6
        } else if throughput_mb_s < 18.0 {
            2
        } else {
            4
        };
        self.set_preferred_parallel_streams(target);
        self.preferred_parallel_streams()
    }

    pub fn set_organize_by_date(&self, enabled: bool) {
        self.inner.organize_by_date.store(enabled, Ordering::Relaxed);
    }

    pub fn organize_by_date(&self) -> bool {
        self.inner.organize_by_date.load(Ordering::Relaxed)
    }

    pub fn set_download_dir(&self, dir: PathBuf) -> Result<(), TransferError> {
        fs::create_dir_all(&dir)?;
        *self.inner.download_dir.write().unwrap() = dir;
        Ok(())
    }

    pub fn download_dir(&self) -> PathBuf {
        self.inner.download_dir.read().unwrap().clone()
    }

    pub fn is_peer_trusted(&self, device_id: &str) -> bool {
        self.inner.trusted.is_device_id_trusted(device_id)
    }

    pub fn current_psk(&self) -> [u8; 32] {
        *self.inner.psk.read().unwrap()
    }

    pub fn set_psk(&self, new_psk: [u8; 32]) {
        *self.inner.psk.write().unwrap() = new_psk;
        self.inner.peers.clear();
        let _ = self.inner.events.send(TransferEvent::PeersUpdated(Vec::new()));
        self.trigger_rescan();
    }

    pub fn set_auto_trust_psk_peers(&self, enabled: bool) {
        self.inner
            .auto_trust_psk_peers
            .store(enabled, Ordering::Relaxed);
        let _ = self
            .inner
            .events
            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
    }

    pub fn list_trusted_peers(&self) -> Vec<TrustedPeer> {
        let mut list = self.inner.trusted.list();
        list.sort_by(|a, b| b.paired_at.cmp(&a.paired_at));
        list
    }

    pub fn trust_peer_direct(&self, peer_id: &str) -> Result<(), TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;
        self.inner.trusted.trust_peer(
            peer.device_id,
            peer.device_name,
            peer.identity_pubkey_hex,
        );
        let _ = self
            .inner
            .events
            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
        Ok(())
    }

    pub fn remove_trusted_peer(&self, device_id: &str) {
        self.inner.trusted.remove_peer(device_id);
        let _ = self
            .inner
            .events
            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
    }

    pub fn set_sync_handler(&self, handler: Arc<dyn SyncTargetHandler>) {
        *self.inner.sync_handler.write().unwrap() = Some(handler);
    }

    pub fn set_smart_rules(&self, rules: Vec<SmartRuleConfig>) {
        *self.inner.smart_rules.write().unwrap() = rules;
    }

    pub fn update_trusted_peer_rules(
        &self,
        device_id: &str,
        alias: Option<String>,
        custom_download_dir: Option<String>,
        auto_accept_override: Option<bool>,
        pinned: bool,
    ) -> Result<TrustedPeer, TransferError> {
        if !self.inner.trusted.is_device_id_trusted(device_id) {
            let peer = self
                .inner
                .peers
                .get(device_id)
                .ok_or_else(|| TransferError::PeerNotFound(device_id.to_string()))?;
            self.inner.trusted.trust_peer(
                peer.device_id,
                peer.device_name,
                peer.identity_pubkey_hex,
            );
        }
        let updated = self
            .inner
            .trusted
            .update_peer_rules(
                device_id,
                alias,
                custom_download_dir,
                auto_accept_override,
                pinned,
            )
            .map_err(TransferError::Protocol)?;
        let _ = self
            .inner
            .events
            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
        Ok(updated)
    }

    pub fn list_incomplete_transfers(&self) -> Vec<IncompleteTransferInfo> {
        let download_dir = self.download_dir();
        if !download_dir.exists() {
            return Vec::new();
        }
        let mut results = Vec::new();
        for entry in WalkDir::new(&download_dir).follow_links(false).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let path_str = path.to_string_lossy().to_string();
            let prefix = if let Some(p) = path_str.strip_suffix(".ljruipart") {
                p
            } else if let Some(p) = path_str.strip_suffix(".ljruidrop.meta") {
                p
            } else {
                continue;
            };
            let Ok(raw) = fs::read_to_string(path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<ResumeMeta>(&raw) else {
                continue;
            };
            if meta.chunk_size == 0 {
                continue;
            }
            let part_path = PathBuf::from(format!("{}.ljruidrop.part", prefix));
            let total_chunks = if meta.file_size == 0 {
                0
            } else {
                meta.file_size.div_ceil(meta.chunk_size as u64) as u32
            };
            let mut seen = HashSet::new();
            let mut downloaded_bytes = 0u64;
            for &ci in &meta.completed_chunks {
                if ci < total_chunks && seen.insert(ci) {
                    downloaded_bytes += chunk_byte_len(meta.file_size, ci, meta.chunk_size) as u64;
                }
            }
            downloaded_bytes = downloaded_bytes.min(meta.file_size);
            let percent = if meta.file_size == 0 {
                100.0
            } else {
                ((downloaded_bytes as f64 / meta.file_size as f64) * 100.0).min(100.0)
            };
            let file_name = if !meta.file_name.trim().is_empty() {
                meta.file_name
            } else {
                Path::new(prefix)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file.part")
                    .to_string()
            };
            let updated_at = if meta.updated_at > 0 {
                meta.updated_at
            } else {
                entry
                    .metadata()
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
            };
            results.push(IncompleteTransferInfo {
                checkpoint_path: path_str,
                part_path: part_path.to_string_lossy().to_string(),
                file_name,
                downloaded_bytes,
                total_bytes: meta.file_size,
                completed_chunks: seen.len(),
                total_chunks,
                percent,
                updated_at,
            });
        }
        results.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        results
    }

    pub fn discard_incomplete_transfer(&self, checkpoint_path: &Path) -> Result<(), TransferError> {
        let name = checkpoint_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !(name.ends_with(".ljruipart") || name.ends_with(".ljruidrop.meta")) {
            return Err(TransferError::InvalidPath(
                "Đường dẫn checkpoint không hợp lệ".to_string(),
            ));
        }
        let dl_canon = fs::canonicalize(self.download_dir())?;
        let cp_parent = checkpoint_path
            .parent()
            .ok_or_else(|| TransferError::InvalidPath("Thiếu thư mục cha".to_string()))?;
        let cp_parent_canon = fs::canonicalize(cp_parent)?;
        if !cp_parent_canon.starts_with(&dl_canon) {
            return Err(TransferError::InvalidPath(
                "Checkpoint nằm ngoài thư mục tải về".to_string(),
            ));
        }

        let cp_str = checkpoint_path.to_string_lossy();
        let prefix = cp_str
            .strip_suffix(".ljruipart")
            .or_else(|| cp_str.strip_suffix(".ljruidrop.meta"))
            .unwrap_or(&cp_str);
        let part_path = PathBuf::from(format!("{}.ljruidrop.part", prefix));
        let new_meta = PathBuf::from(format!("{}.ljruipart", prefix));
        let legacy_meta = PathBuf::from(format!("{}.ljruidrop.meta", prefix));

        for p in [&new_meta, &legacy_meta, &part_path] {
            if p.exists() {
                fs::remove_file(p)?;
            }
        }
        Ok(())
    }

    pub async fn respond_to_offer(
        &self,
        transfer_id: &str,
        accept: bool,
        skipped_file_indices: Vec<u32>,
    ) -> bool {
        let tx = self.inner.pending_offers.lock().await.remove(transfer_id);
        if let Some(sender) = tx {
            let _ = sender.send(OfferDecision {
                accept,
                skipped_file_indices,
            });
            true
        } else {
            false
        }
    }

    pub async fn pause_transfer(&self, transfer_id: &str) -> bool {
        let ctrl = self.inner.active_controls.lock().await.get(transfer_id).cloned();
        let Some(ctrl) = ctrl else {
            return false;
        };
        ctrl.paused.store(true, Ordering::SeqCst);
        if let Some(mut ev) = ctrl.last_progress.lock().await.clone() {
            ev.status = TransferStatus::Paused;
            ev.speed_mbps = 0.0;
            ev.eta_secs = 0;
            let _ = self.inner.events.send(TransferEvent::TransferProgress(ev));
        }
        true
    }

    pub async fn resume_transfer(&self, transfer_id: &str) -> bool {
        let ctrl = self.inner.active_controls.lock().await.get(transfer_id).cloned();
        let Some(ctrl) = ctrl else {
            return false;
        };
        ctrl.paused.store(false, Ordering::SeqCst);
        ctrl.pause_notify.notify_waiters();
        if let Some(mut ev) = ctrl.last_progress.lock().await.clone() {
            ev.status = TransferStatus::InProgress;
            let _ = self.inner.events.send(TransferEvent::TransferProgress(ev));
        }
        true
    }

    pub async fn cancel_transfer(&self, transfer_id: &str) -> bool {
        let ctrl = self.inner.active_controls.lock().await.get(transfer_id).cloned();
        if let Some(ctrl) = ctrl {
            ctrl.cancelled.store(true, Ordering::SeqCst);
            ctrl.paused.store(false, Ordering::SeqCst);
            ctrl.pause_notify.notify_waiters();
            if let Some(recv) = self.inner.active_receives.lock().await.get(transfer_id) {
                recv.done_notify.notify_waiters();
            }
            true
        } else {
            false
        }
    }

    async fn connect_to_peer(&self, peer: &PeerInfo) -> Result<EncryptedStream, TransferError> {
        let addr = format!("{}:{}", peer.ip, peer.tcp_port);
        let stream = TcpStream::connect(&addr).await?;
        let current_psk = self.current_psk();
        let enc =
            EncryptedStream::connect_and_handshake(stream, &self.inner.identity, &current_psk)
                .await?;
        if hex::encode(enc.peer_pubkey) != peer.identity_pubkey_hex.to_lowercase() {
            return Err(TransferError::Protocol(
                "peer Ed25519 identity key does not match discovered identity".to_string(),
            ));
        }
        Ok(enc)
    }

    async fn connect_to_peer_resilient(&self, peer: &PeerInfo) -> Result<EncryptedStream, TransferError> {
        let mut last_err = None;
        for attempt in 0..3 {
            let current_peer = self
                .inner
                .peers
                .get(&peer.device_id)
                .unwrap_or_else(|| peer.clone());
            match self.connect_to_peer(&current_peer).await {
                Ok(conn) => return Ok(conn),
                Err(err) => {
                    let retryable = matches!(&err, TransferError::Io(_));
                    last_err = Some(err);
                    if !retryable || attempt == 2 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(250 * (attempt as u64 + 1))).await;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| TransferError::PeerNotFound(peer.device_id.clone())))
    }

    /// Initiates TOFU pairing with a peer. Remote displays a 6-digit PIN.
    pub async fn request_pairing(&self, peer_id: &str) -> Result<(), TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let mut conn = self.connect_to_peer(&peer).await?;
        conn.send_control(&WireMessage::PairRequest {
            device_id: self.device_id(),
            device_name: self.inner.device_name.clone(),
            identity_pubkey_hex: self.public_key_hex(),
        })
        .await?;

        match conn.recv_frame().await? {
            Frame::Control(WireMessage::PairChallenge {
                peer_device_id,
                peer_name,
            }) => {
                let _ = self.inner.events.send(TransferEvent::PairingPinRequired {
                    peer_id: peer_device_id,
                    peer_name,
                });
                Ok(())
            }
            Frame::Control(WireMessage::PairResult {
                accepted: false,
                message,
                ..
            }) => Err(TransferError::PairingFailed(message)),
            _ => Err(TransferError::Protocol(
                "unexpected response to PairRequest".to_string(),
            )),
        }
    }

    /// Submits the 6-digit PIN displayed on the remote peer to complete TOFU pairing.
    pub async fn confirm_pairing(&self, peer_id: &str, pin: &str) -> Result<(), TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let mut conn = self.connect_to_peer(&peer).await?;
        conn.send_control(&WireMessage::PairVerify {
            device_id: self.device_id(),
            device_name: self.inner.device_name.clone(),
            identity_pubkey_hex: self.public_key_hex(),
            pin: pin.trim().to_string(),
        })
        .await?;

        match conn.recv_frame().await? {
            Frame::Control(WireMessage::PairResult {
                accepted: true,
                peer_device_id,
                peer_name,
                identity_pubkey_hex,
                ..
            }) => {
                if hex::encode(conn.peer_pubkey) != identity_pubkey_hex.to_lowercase() {
                    return Err(TransferError::PairingFailed(
                        "peer key mismatch in pairing result".to_string(),
                    ));
                }
                self.inner.trusted.trust_peer(
                    peer_device_id.clone(),
                    peer_name.clone(),
                    identity_pubkey_hex,
                );
                let _ = self.inner.events.send(TransferEvent::PeerPaired {
                    peer_id: peer_device_id,
                    peer_name,
                });
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
                Ok(())
            }
            Frame::Control(WireMessage::PairResult {
                accepted: false,
                message,
                ..
            }) => Err(TransferError::PairingFailed(message)),
            _ => Err(TransferError::Protocol(
                "unexpected response to PairVerify".to_string(),
            )),
        }
    }

    /// Sends one or more files/folders to a peer using encrypted streaming chunks.
    pub async fn send_paths(
        &self,
        peer_id: &str,
        paths: Vec<PathBuf>,
    ) -> Result<String, TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let mut expanded = tokio::task::spawn_blocking(move || expand_paths(&paths))
            .await
            .map_err(|e| TransferError::Protocol(e.to_string()))??;

        if expanded.is_empty() {
            return Err(TransferError::Protocol("no files found to send".to_string()));
        }

        // Priority Queue: send small files (< 8 MB) first so recipients can preview docs/images immediately.
        sort_paths_by_priority(&mut expanded);

        let transfer_id = Uuid::new_v4().to_string();
        let total_bytes: u64 = expanded.iter().map(|(_, _, sz)| *sz).sum();
        let file_count = expanded.len();
        let display_name = if file_count == 1 {
            expanded[0].1.clone()
        } else {
            format!("{} (+{} mục)", expanded[0].1, file_count - 1)
        };

        let files: Vec<FileOffer> = expanded
            .iter()
            .map(|(_, rel, size)| FileOffer {
                relative_path: rel.clone(),
                size: *size,
                total_chunks: compute_total_chunks(*size, CHUNK_SIZE as u32),
            })
            .collect();

        let has_large_file = expanded.iter().any(|(_, _, sz)| *sz > PARALLEL_THRESHOLD);
        let parallel_streams: u8 = if has_large_file {
            self.preferred_parallel_streams()
        } else {
            1
        };

        let transfer_control = Arc::new(ActiveTransferControl::new());
        self.inner
            .active_controls
            .lock()
            .await
            .insert(transfer_id.clone(), transfer_control.clone());

        // Resilient retry with exponential backoff on transient LAN/IP hiccups
        let mut result = Ok(());
        for attempt in 0..3 {
            let latest_peer = self
                .inner
                .peers
                .get(peer_id)
                .unwrap_or_else(|| peer.clone());
            result = self
                .run_send_files(
                    &transfer_id,
                    &latest_peer,
                    expanded.clone(),
                    files.clone(),
                    display_name.clone(),
                    total_bytes,
                    parallel_streams,
                    transfer_control.clone(),
                    None,
                    None,
                    None,
                )
                .await;

            match &result {
                Ok(()) => break,
                Err(TransferError::Io(_)) if attempt < 2 && !transfer_control.is_cancelled() => {
                    tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
                }
                Err(_) => break,
            }
        }

        self.inner.active_controls.lock().await.remove(&transfer_id);

        if let Err(ref err) = result {
            let status = match err {
                TransferError::Cancelled => TransferStatus::Cancelled,
                TransferError::Rejected(_) => TransferStatus::Rejected,
                _ => TransferStatus::Failed,
            };
            let _ = self
                .inner
                .events
                .send(TransferEvent::TransferProgress(TransferProgressEvent {
                    transfer_id: transfer_id.clone(),
                    direction: TransferDirection::Send,
                    peer_id: peer.device_id.clone(),
                    peer_name: peer.device_name.clone(),
                    file_name: display_name,
                    file_count,
                    bytes_transferred: 0,
                    total_bytes,
                    percent: 0.0,
                    speed_mbps: 0.0,
                    eta_secs: 0,
                    status,
                    error: Some(err.to_string()),
                    is_clipboard: false,
                }));
        }

        result.map(|_| transfer_id)
    }

    /// Pushes a verified portable executable update to a trusted peer over PSK + E2EE.
    pub async fn send_app_update(
        &self,
        peer_id: &str,
        exe_path: PathBuf,
        version: String,
        sha256: String,
    ) -> Result<String, TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let meta = fs::metadata(&exe_path)?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(TransferError::Protocol(
                "Invalid executable file for self-update".to_string(),
            ));
        }

        let size = meta.len();
        let transfer_id = Uuid::new_v4().to_string();
        let display_name = format!("LjruiDrop v{} Update", version);
        let expanded = vec![(exe_path, "ljruidrop.update.exe".to_string(), size)];
        let files = vec![FileOffer {
            relative_path: "ljruidrop.update.exe".to_string(),
            size,
            total_chunks: compute_total_chunks(size, CHUNK_SIZE as u32),
        }];
        let parallel_streams: u8 = if size > PARALLEL_THRESHOLD {
            self.preferred_parallel_streams()
        } else {
            1
        };

        let transfer_control = Arc::new(ActiveTransferControl::new());
        self.inner
            .active_controls
            .lock()
            .await
            .insert(transfer_id.clone(), transfer_control.clone());

        let result = self
            .run_send_files(
                &transfer_id,
                &peer,
                expanded,
                files,
                display_name.clone(),
                size,
                parallel_streams,
                transfer_control,
                Some(UpdateOfferMeta { version, sha256 }),
                None,
                None,
            )
            .await;

        self.inner.active_controls.lock().await.remove(&transfer_id);
        result.map(|_| transfer_id)
    }

    /// Sends a single file belonging to a 2-way Live Folder Sync pair to a trusted peer.
    pub async fn send_sync_file(
        &self,
        peer_id: &str,
        sync_pair_id: &str,
        root_dir: &Path,
        full_path: &Path,
        base_hash_hex: Option<String>,
    ) -> Result<String, TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;
        let rel = full_path
            .strip_prefix(root_dir)
            .map_err(|_| TransferError::InvalidPath(full_path.display().to_string()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        sanitize_relative_path(&rel_str)?;

        let meta = fs::metadata(full_path)?;
        if !meta.is_file() {
            return Err(TransferError::InvalidPath(full_path.display().to_string()));
        }
        let size = meta.len();
        let transfer_id = Uuid::new_v4().to_string();
        let expanded = vec![(full_path.to_path_buf(), rel_str.clone(), size)];
        let files = vec![FileOffer {
            relative_path: rel_str.clone(),
            size,
            total_chunks: compute_total_chunks(size, CHUNK_SIZE as u32),
        }];
        let parallel_streams: u8 = if size > PARALLEL_THRESHOLD {
            self.preferred_parallel_streams()
        } else {
            1
        };
        let transfer_control = Arc::new(ActiveTransferControl::new());
        self.inner
            .active_controls
            .lock()
            .await
            .insert(transfer_id.clone(), transfer_control.clone());

        let result = self
            .run_send_files(
                &transfer_id,
                &peer,
                expanded,
                files,
                format!("Sync: {}", rel_str),
                size,
                parallel_streams,
                transfer_control,
                None,
                Some(sync_pair_id.to_string()),
                base_hash_hex,
            )
            .await;

        self.inner.active_controls.lock().await.remove(&transfer_id);
        result.map(|_| transfer_id)
    }

    /// Notifies a trusted peer to delete a file belonging to a Live Folder Sync pair.
    pub async fn send_sync_delete(
        &self,
        peer_id: &str,
        pair_id: &str,
        rel_path: &str,
    ) -> Result<(), TransferError> {
        sanitize_relative_path(rel_path)?;
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;
        let mut conn = self.connect_to_peer(&peer).await?;
        conn.send_control(&WireMessage::SyncDelete {
            pair_id: pair_id.to_string(),
            sender_device_id: self.device_id(),
            relative_path: rel_path.to_string(),
        })
        .await?;
        match conn.recv_frame().await? {
            Frame::Control(WireMessage::SyncDeleteAck { ok: true, .. }) => Ok(()),
            Frame::Control(WireMessage::SyncDeleteAck { ok: false, .. }) => Err(
                TransferError::Protocol("remote peer rejected sync delete".to_string()),
            ),
            _ => Err(TransferError::Protocol(
                "expected SyncDeleteAck from peer".to_string(),
            )),
        }
    }

    /// Benchmarks E2EE LAN RTT, jitter and throughput using RAM-only parallel encrypted streams.
    pub async fn run_lan_benchmark(
        &self,
        peer_id: &str,
        size_mb: u64,
        streams: u8,
    ) -> Result<LanBenchmarkReport, TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let clamped_mb = size_mb.clamp(8, 1024);
        let stream_count = streams.clamp(1, 8);

        // 1. Measure RTT + Jitter across 5 encrypted Ping/Pong rounds on one TCP stream
        let mut ping_conn = self.connect_to_peer(&peer).await?;
        let mut rtts = Vec::with_capacity(5);
        for nonce in 1..=5u64 {
            let t0 = Instant::now();
            ping_conn
                .send_control(&WireMessage::BenchmarkPing { nonce })
                .await?;
            match ping_conn.recv_frame().await? {
                Frame::Control(WireMessage::BenchmarkPong { nonce: got }) if got == nonce => {
                    rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
                }
                _ => {
                    return Err(TransferError::Protocol(
                        "unexpected response to BenchmarkPing".to_string(),
                    ));
                }
            }
        }
        drop(ping_conn);

        let latency_ms = rtts.iter().sum::<f64>() / (rtts.len() as f64);
        let variance = rtts
            .iter()
            .map(|r| (r - latency_ms).powi(2))
            .sum::<f64>()
            / (rtts.len() as f64);
        let jitter_ms = variance.sqrt();

        // 2. Measure E2EE throughput using RAM-only reusable buffers across parallel TCP streams
        let total_bytes = clamped_mb * 1024 * 1024;
        let per_stream = total_bytes / (stream_count as u64);
        let remainder = total_bytes % (stream_count as u64);

        const BLOCK_BYTES: usize = 1024 * 1024; // 1 MB encrypted frames
        let block_buf = Arc::new(vec![0xA5u8; BLOCK_BYTES]);

        let mut conns = Vec::with_capacity(stream_count as usize);
        for idx in 0..stream_count {
            let bytes_for_stream = per_stream + if idx == 0 { remainder } else { 0 };
            let mut conn = self.connect_to_peer(&peer).await?;
            conn.send_control(&WireMessage::BenchmarkSink {
                total_bytes: bytes_for_stream,
            })
            .await?;
            conns.push((conn, bytes_for_stream));
        }

        let started = Instant::now();
        let mut join_set = tokio::task::JoinSet::new();
        for (mut conn, bytes_for_stream) in conns {
            let buf = block_buf.clone();
            join_set.spawn(async move {
                let mut sent: u64 = 0;
                while sent < bytes_for_stream {
                    let take = ((bytes_for_stream - sent) as usize).min(buf.len());
                    conn.send_benchmark_data(&buf[..take]).await?;
                    sent += take as u64;
                }
                match conn.recv_frame().await? {
                    Frame::Control(WireMessage::BenchmarkAck { received_bytes, .. }) => {
                        Ok::<u64, TransferError>(received_bytes)
                    }
                    _ => Err(TransferError::Protocol(
                        "expected BenchmarkAck from peer".to_string(),
                    )),
                }
            });
        }

        let mut bytes_sent: u64 = 0;
        while let Some(res) = join_set.join_next().await {
            bytes_sent += res.map_err(|e| TransferError::Protocol(e.to_string()))??;
        }
        let duration_ms = started.elapsed().as_millis().max(1) as u64;
        let secs = duration_ms as f64 / 1000.0;
        let throughput_mb_s = (bytes_sent as f64 / (1024.0 * 1024.0)) / secs;
        let throughput_mbps = (bytes_sent as f64 * 8.0) / secs / 1_000_000.0;
        self.adapt_parallel_streams_from_benchmark(throughput_mb_s);

        let mut diagnosis = if throughput_mb_s >= 200.0 {
            "Mạng LAN 2.5G/10G rất mạnh — đạt hiệu năng E2EE tối đa.".to_string()
        } else if throughput_mb_s >= 85.0 {
            "Cáp Gigabit / Wi-Fi 6 đạt chuẩn — đủ truyền file lớn 4K/ISO cực nhanh.".to_string()
        } else if throughput_mb_s >= 30.0 {
            "Tốc độ Wi-Fi ổn định — cắm cáp LAN Gigabit nếu cần vượt 100 MB/s.".to_string()
        } else if throughput_mb_s >= 10.0 {
            "Có dấu hiệu nghẽn Wi-Fi 2.4GHz hoặc cáp 100 Mbps — kiểm tra lại dây mạng/băng tần 5GHz.".to_string()
        } else {
            "Băng thông rất thấp — nghi ngờ nghẽn mạng nặng, nhiễu sóng hoặc khoảng cách xa router.".to_string()
        };
        if jitter_ms > 15.0 || latency_ms > 20.0 {
            diagnosis.push_str(&format!(
                " (Độ trễ/jitter hơi cao: {:.1} ms / ±{:.1} ms)",
                latency_ms, jitter_ms
            ));
        }

        Ok(LanBenchmarkReport {
            peer_id: peer.device_id,
            peer_name: peer.alias.unwrap_or(peer.device_name),
            latency_ms: (latency_ms * 100.0).round() / 100.0,
            jitter_ms: (jitter_ms * 100.0).round() / 100.0,
            throughput_mb_s: (throughput_mb_s * 100.0).round() / 100.0,
            throughput_mbps: (throughput_mbps * 10.0).round() / 10.0,
            bytes_sent,
            duration_ms,
            streams_used: stream_count,
            diagnosis,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_send_files(
        &self,
        transfer_id: &str,
        peer: &PeerInfo,
        expanded: Vec<(PathBuf, String, u64)>,
        files: Vec<FileOffer>,
        display_name: String,
        total_bytes: u64,
        parallel_streams: u8,
        transfer_control: Arc<ActiveTransferControl>,
        update_meta: Option<UpdateOfferMeta>,
        sync_pair_id: Option<String>,
        sync_base_hash: Option<String>,
    ) -> Result<(), TransferError> {
        let mut control = self.connect_to_peer_resilient(peer).await?;

        let init_ev = TransferProgressEvent {
            transfer_id: transfer_id.to_string(),
            direction: TransferDirection::Send,
            peer_id: peer.device_id.clone(),
            peer_name: peer.device_name.clone(),
            file_name: display_name.clone(),
            file_count: files.len(),
            bytes_transferred: 0,
            total_bytes,
            percent: 0.0,
            speed_mbps: 0.0,
            eta_secs: 0,
            status: TransferStatus::Pending,
            error: None,
            is_clipboard: false,
        };
        transfer_control.record_progress(&init_ev).await;
        let _ = self
            .inner
            .events
            .send(TransferEvent::TransferProgress(init_ev));

        let (is_app_update, update_version, update_sha256) = match update_meta {
            Some(m) => (true, Some(m.version), Some(m.sha256)),
            None => (false, None, None),
        };

        // Block-level Delta Sync negotiation for large (>= 32 MB) sync files
        let mut delta_reuse_chunks: Vec<u32> = Vec::new();
        if let Some(ref pair_id) = sync_pair_id {
            if files.len() == 1 && files[0].size >= DELTA_SYNC_THRESHOLD {
                control
                    .send_control(&WireMessage::DeltaManifestRequest {
                        pair_id: pair_id.clone(),
                        sender_device_id: self.device_id(),
                        relative_path: files[0].relative_path.clone(),
                        file_size: files[0].size,
                        block_size: CHUNK_SIZE as u32,
                    })
                    .await?;
                if let Frame::Control(WireMessage::DeltaManifestResponse {
                    exists: true,
                    file_size: remote_size,
                    blocks,
                }) = control.recv_frame().await?
                {
                    if !blocks.is_empty() && remote_size > 0 {
                        let local_path = expanded[0].0.clone();
                        let local_blocks = tokio::task::spawn_blocking(move || {
                            compute_file_block_hashes(&local_path, CHUNK_SIZE as u32)
                        })
                        .await
                        .map_err(|e| TransferError::Protocol(e.to_string()))??;
                        let remote_map: HashMap<u32, String> = blocks
                            .into_iter()
                            .map(|b| (b.block_index, b.blake3_hex))
                            .collect();
                        for lb in local_blocks {
                            if let Some(r_hex) = remote_map.get(&lb.block_index) {
                                if r_hex.eq_ignore_ascii_case(&lb.blake3_hex) {
                                    delta_reuse_chunks.push(lb.block_index);
                                }
                            }
                        }
                    }
                }
            }
        }

        control
            .send_control(&WireMessage::TransferOffer {
                transfer_id: transfer_id.to_string(),
                sender_device_id: self.device_id(),
                sender_name: self.inner.device_name.clone(),
                files: files.clone(),
                chunk_size: CHUNK_SIZE as u32,
                is_clipboard: false,
                clipboard_mime: None,
                parallel_streams,
                is_app_update,
                update_version,
                update_sha256,
                sync_pair_id,
                sync_base_hash,
                delta_reuse_chunks,
            })
            .await?;

        let (session_token, completed_chunks, skipped_file_indices) = match control.recv_frame().await? {
            Frame::Control(WireMessage::TransferAccept {
                session_token,
                completed_chunks,
                skipped_file_indices,
                ..
            }) => (session_token, completed_chunks, skipped_file_indices),
            Frame::Control(WireMessage::TransferReject { reason, .. }) => {
                return Err(TransferError::Rejected(reason));
            }
            _ => {
                return Err(TransferError::Protocol(
                    "expected TransferAccept or TransferReject".to_string(),
                ))
            }
        };

        let skipped_set: HashSet<usize> = skipped_file_indices.into_iter().map(|i| i as usize).collect();
        let selected_file_count = files
            .iter()
            .enumerate()
            .filter(|(fi, _)| !skipped_set.contains(fi))
            .count()
            .max(1);
        let selected_total_bytes: u64 = files
            .iter()
            .enumerate()
            .filter(|(fi, _)| !skipped_set.contains(fi))
            .map(|(_, f)| f.size)
            .sum();

        // Build queue of remaining (file_index, chunk_index) pairs (supports resume & selective skip).
        let mut queue = VecDeque::new();
        let mut already_bytes: u64 = 0;
        for (fi, offer) in files.iter().enumerate() {
            if skipped_set.contains(&fi) {
                continue;
            }
            let done_set: HashSet<u32> = completed_chunks
                .get(fi)
                .map(|v| v.iter().copied().collect())
                .unwrap_or_default();
            for ci in 0..offer.total_chunks {
                if done_set.contains(&ci) {
                    already_bytes += chunk_byte_len(offer.size, ci, CHUNK_SIZE as u32) as u64;
                } else {
                    queue.push_back((fi, ci));
                }
            }
        }

        let tracker = Arc::new(Mutex::new(SpeedTracker::new(
            selected_total_bytes,
            already_bytes,
        )));
        let pacer = Arc::new(BandwidthPacer::new());
        let file_paths: Arc<Vec<(PathBuf, u64)>> = Arc::new(
            expanded
                .into_iter()
                .map(|(path, _, size)| (path, size))
                .collect(),
        );

        let use_parallel = parallel_streams > 1 && queue.len() > 1;
        if use_parallel {
            let worker_count = (parallel_streams as usize).min(queue.len());
            let shared_queue = Arc::new(Mutex::new(queue));
            let mut handles = Vec::with_capacity(worker_count);

            for _ in 0..worker_count {
                let eng = self.clone();
                let peer_c = peer.clone();
                let tid = transfer_id.to_string();
                let token = session_token.clone();
                let q = shared_queue.clone();
                let paths = file_paths.clone();
                let tctrl = transfer_control.clone();
                let pacer_c = pacer.clone();
                let trk = tracker.clone();
                let dname = display_name.clone();
                let fcount = selected_file_count;

                handles.push(tokio::spawn(async move {
                    let mut worker_conn = eng.connect_to_peer(&peer_c).await?;
                    worker_conn
                        .send_control(&WireMessage::StreamAttach {
                            transfer_id: tid.clone(),
                            session_token: token,
                        })
                        .await?;
                    match worker_conn.recv_frame().await? {
                        Frame::Control(WireMessage::StreamAttached { ok: true, .. }) => {}
                        Frame::Control(WireMessage::StreamAttached {
                            ok: false, message, ..
                        }) => {
                            return Err(TransferError::Protocol(
                                message.unwrap_or_else(|| "StreamAttach rejected".to_string()),
                            ));
                        }
                        _ => {
                            return Err(TransferError::Protocol(
                                "unexpected StreamAttach response".to_string(),
                            ));
                        }
                    }

                    loop {
                        tctrl.wait_if_paused().await?;
                        let next_job = q.lock().await.pop_front();
                        let Some((fi, ci)) = next_job else {
                            break;
                        };
                        let (path, size) = paths[fi].clone();
                        let bypass_lz4 = should_bypass_lz4(&path);
                        let raw = read_chunk_blocking(path, size, ci, CHUNK_SIZE as u32).await?;
                        let raw_len = raw.len() as u64;
                        let limit = eng.inner.max_bandwidth_mbps.load(Ordering::Relaxed);
                        pacer_c.throttle(raw_len, limit, &tctrl).await?;
                        tctrl.wait_if_paused().await?;
                        let frame = ChunkFrame::from_raw_with_hint(fi as u32, ci, raw, bypass_lz4);
                        worker_conn.send_chunk(&frame).await?;

                        match worker_conn.recv_frame().await? {
                            Frame::Control(WireMessage::ChunkAck { .. }) => {}
                            Frame::Control(WireMessage::TransferCancel { .. }) => {
                                return Err(TransferError::Cancelled);
                            }
                            _ => {
                                return Err(TransferError::Protocol(
                                    "expected ChunkAck on worker stream".to_string(),
                                ));
                            }
                        }

                        let mut t = trk.lock().await;
                        t.record(raw_len);
                        if t.should_emit() {
                            let ev = TransferProgressEvent {
                                transfer_id: tid.clone(),
                                direction: TransferDirection::Send,
                                peer_id: peer_c.device_id.clone(),
                                peer_name: peer_c.device_name.clone(),
                                file_name: dname.clone(),
                                file_count: fcount,
                                bytes_transferred: t.transferred,
                                total_bytes: selected_total_bytes,
                                percent: t.percent(),
                                speed_mbps: t.speed_mbps(),
                                eta_secs: t.eta_secs(),
                                status: if tctrl.paused.load(Ordering::SeqCst) {
                                    TransferStatus::Paused
                                } else {
                                    TransferStatus::InProgress
                                },
                                error: None,
                                is_clipboard: false,
                            };
                            tctrl.record_progress(&ev).await;
                            let _ = eng.inner.events.send(TransferEvent::TransferProgress(ev));
                        }
                    }
                    Ok::<(), TransferError>(())
                }));
            }

            for h in handles {
                h.await
                    .map_err(|e| TransferError::Protocol(e.to_string()))??;
            }
        } else {
            while let Some((fi, ci)) = queue.pop_front() {
                if let Err(TransferError::Cancelled) = transfer_control.wait_if_paused().await {
                    let _ = control
                        .send_control(&WireMessage::TransferCancel {
                            transfer_id: transfer_id.to_string(),
                        })
                        .await;
                    return Err(TransferError::Cancelled);
                }

                let (path, size) = file_paths[fi].clone();
                let bypass_lz4 = should_bypass_lz4(&path);
                let raw = read_chunk_blocking(path, size, ci, CHUNK_SIZE as u32).await?;
                let raw_len = raw.len() as u64;
                let limit = self.inner.max_bandwidth_mbps.load(Ordering::Relaxed);
                if let Err(TransferError::Cancelled) =
                    pacer.throttle(raw_len, limit, &transfer_control).await
                {
                    let _ = control
                        .send_control(&WireMessage::TransferCancel {
                            transfer_id: transfer_id.to_string(),
                        })
                        .await;
                    return Err(TransferError::Cancelled);
                }
                transfer_control.wait_if_paused().await?;
                let frame = ChunkFrame::from_raw_with_hint(fi as u32, ci, raw, bypass_lz4);
                control.send_chunk(&frame).await?;

                match control.recv_frame().await? {
                    Frame::Control(WireMessage::ChunkAck { .. }) => {}
                    Frame::Control(WireMessage::TransferCancel { .. }) => {
                        return Err(TransferError::Cancelled);
                    }
                    _ => {
                        return Err(TransferError::Protocol(
                            "expected ChunkAck on control stream".to_string(),
                        ));
                    }
                }

                let mut t = tracker.lock().await;
                t.record(raw_len);
                if t.should_emit() {
                    let ev = TransferProgressEvent {
                        transfer_id: transfer_id.to_string(),
                        direction: TransferDirection::Send,
                        peer_id: peer.device_id.clone(),
                        peer_name: peer.device_name.clone(),
                        file_name: display_name.clone(),
                        file_count: selected_file_count,
                        bytes_transferred: t.transferred,
                        total_bytes: selected_total_bytes,
                        percent: t.percent(),
                        speed_mbps: t.speed_mbps(),
                        eta_secs: t.eta_secs(),
                        status: if transfer_control.paused.load(Ordering::SeqCst) {
                            TransferStatus::Paused
                        } else {
                            TransferStatus::InProgress
                        },
                        error: None,
                        is_clipboard: false,
                    };
                    transfer_control.record_progress(&ev).await;
                    let _ = self
                        .inner
                        .events
                        .send(TransferEvent::TransferProgress(ev));
                }
            }
        }

        // Await final confirmation from receiver
        match control.recv_frame().await? {
            Frame::Control(WireMessage::TransferComplete { ok: true, .. }) => {
                let avg = tracker.lock().await.avg_speed_mbps();
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferProgress(TransferProgressEvent {
                        transfer_id: transfer_id.to_string(),
                        direction: TransferDirection::Send,
                        peer_id: peer.device_id.clone(),
                        peer_name: peer.device_name.clone(),
                        file_name: display_name.clone(),
                        file_count: selected_file_count,
                        bytes_transferred: selected_total_bytes,
                        total_bytes: selected_total_bytes,
                        percent: 100.0,
                        speed_mbps: avg,
                        eta_secs: 0,
                        status: TransferStatus::Completed,
                        error: None,
                        is_clipboard: false,
                    }));
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferHistoryRecorded(TransferHistoryItem {
                        id: transfer_id.to_string(),
                        direction: TransferDirection::Send,
                        peer_name: peer.device_name.clone(),
                        file_name: display_name,
                        file_count: selected_file_count,
                        total_bytes: selected_total_bytes,
                        avg_speed_mbps: avg,
                        verified_blake3: true,
                        status: TransferStatus::Completed,
                        timestamp: now_unix(),
                        saved_paths: Vec::new(),
                        is_clipboard: false,
                        quick_text: None,
                    }));
                Ok(())
            }
            Frame::Control(WireMessage::TransferComplete {
                ok: false, error, ..
            }) => Err(TransferError::Protocol(
                error.unwrap_or_else(|| "receiver reported transfer failure".to_string()),
            )),
            _ => Err(TransferError::Protocol(
                "expected TransferComplete from receiver".to_string(),
            )),
        }
    }

    /// Sends encrypted clipboard content (UTF-8 text or PNG/RGBA image bytes) to a peer.
    pub async fn send_clipboard(
        &self,
        peer_id: &str,
        mime: String,
        data: Vec<u8>,
    ) -> Result<String, TransferError> {
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let total_bytes = data.len() as u64;
        if total_bytes > MAX_CLIPBOARD_BYTES {
            return Err(TransferError::Protocol(
                "clipboard payload exceeds 64 MB limit".to_string(),
            ));
        }

        let transfer_id = Uuid::new_v4().to_string();
        let total_chunks = compute_total_chunks(total_bytes, CHUNK_SIZE as u32);
        let label = if mime.starts_with("image/") {
            "Clipboard Image".to_string()
        } else {
            "Clipboard Text".to_string()
        };

        let mut control = self.connect_to_peer(&peer).await?;
        control
            .send_control(&WireMessage::TransferOffer {
                transfer_id: transfer_id.clone(),
                sender_device_id: self.device_id(),
                sender_name: self.inner.device_name.clone(),
                files: vec![FileOffer {
                    relative_path: "clipboard.bin".to_string(),
                    size: total_bytes,
                    total_chunks,
                }],
                chunk_size: CHUNK_SIZE as u32,
                is_clipboard: true,
                clipboard_mime: Some(mime),
                parallel_streams: 1,
                is_app_update: false,
                update_version: None,
                update_sha256: None,
                sync_pair_id: None,
                sync_base_hash: None,
                delta_reuse_chunks: Vec::new(),
            })
            .await?;

        match control.recv_frame().await? {
            Frame::Control(WireMessage::TransferAccept { .. }) => {}
            Frame::Control(WireMessage::TransferReject { reason, .. }) => {
                return Err(TransferError::Rejected(reason));
            }
            _ => {
                return Err(TransferError::Protocol(
                    "expected TransferAccept for clipboard".to_string(),
                ))
            }
        }

        let started = Instant::now();
        for ci in 0..total_chunks {
            let start = ci as usize * CHUNK_SIZE;
            let end = (start + CHUNK_SIZE).min(data.len());
            let frame = ChunkFrame::from_raw(0, ci, data[start..end].to_vec());
            control.send_chunk(&frame).await?;
            match control.recv_frame().await? {
                Frame::Control(WireMessage::ChunkAck { .. }) => {}
                _ => {
                    return Err(TransferError::Protocol(
                        "expected ChunkAck for clipboard chunk".to_string(),
                    ))
                }
            }
        }

        match control.recv_frame().await? {
            Frame::Control(WireMessage::TransferComplete { ok: true, .. }) => {
                let secs = started.elapsed().as_secs_f64().max(0.01);
                let avg = (total_bytes as f64 / (1024.0 * 1024.0)) / secs;
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferHistoryRecorded(TransferHistoryItem {
                        id: transfer_id.clone(),
                        direction: TransferDirection::Send,
                        peer_name: peer.device_name,
                        file_name: label,
                        file_count: 1,
                        total_bytes,
                        avg_speed_mbps: avg,
                        verified_blake3: true,
                        status: TransferStatus::Completed,
                        timestamp: now_unix(),
                        saved_paths: Vec::new(),
                        is_clipboard: true,
                        quick_text: None,
                    }));
                Ok(transfer_id)
            }
            Frame::Control(WireMessage::TransferComplete { error, .. }) => Err(
                TransferError::Protocol(error.unwrap_or_else(|| "clipboard failed".to_string())),
            ),
            _ => Err(TransferError::Protocol(
                "expected TransferComplete for clipboard".to_string(),
            )),
        }
    }

    /// Sends a quick text note or URL directly over PSK + E2EE without touching the local clipboard.
    pub async fn send_quick_text(
        &self,
        peer_id: &str,
        text: String,
    ) -> Result<String, TransferError> {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return Err(TransferError::Protocol(
                "Nội dung ghi chú không được để trống".to_string(),
            ));
        }
        if trimmed.len() > MAX_QUICK_TEXT_BYTES {
            return Err(TransferError::Protocol(
                "Ghi chú vượt quá giới hạn 1 MB".to_string(),
            ));
        }
        let peer = self
            .inner
            .peers
            .get(peer_id)
            .ok_or_else(|| TransferError::PeerNotFound(peer_id.to_string()))?;

        let transfer_id = Uuid::new_v4().to_string();
        let ts = now_unix();
        let total_bytes = trimmed.len() as u64;
        let preview: String = trimmed.chars().take(60).collect();

        let mut conn = self.connect_to_peer(&peer).await?;
        conn.send_control(&WireMessage::QuickText {
            transfer_id: transfer_id.clone(),
            sender_device_id: self.device_id(),
            sender_name: self.inner.device_name.clone(),
            text: trimmed.clone(),
            timestamp: ts,
        })
        .await?;

        match conn.recv_frame().await? {
            Frame::Control(WireMessage::QuickTextAck { .. }) => {
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferHistoryRecorded(TransferHistoryItem {
                        id: transfer_id.clone(),
                        direction: TransferDirection::Send,
                        peer_name: peer.device_name,
                        file_name: format!("Ghi chú: {}", preview),
                        file_count: 1,
                        total_bytes,
                        avg_speed_mbps: 0.0,
                        verified_blake3: true,
                        status: TransferStatus::Completed,
                        timestamp: ts,
                        saved_paths: Vec::new(),
                        is_clipboard: true,
                        quick_text: Some(trimmed),
                    }));
                Ok(transfer_id)
            }
            _ => Err(TransferError::Protocol(
                "expected QuickTextAck from receiver".to_string(),
            )),
        }
    }

    async fn handle_incoming_connection(
        &self,
        stream: TcpStream,
        remote_addr: SocketAddr,
    ) -> Result<(), TransferError> {
        let current_psk = self.current_psk();
        let mut conn = match EncryptedStream::accept_and_handshake(
            stream,
            &self.inner.identity,
            &current_psk,
        )
        .await
        {
            Ok(c) => c,
            Err(err) => {
                let stats = self.inner.security_shield.record_tcp_reject(remote_addr.ip());
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::SecurityShieldUpdated(stats));
                return Err(err);
            }
        };
        let first = conn.recv_frame().await?;
        let Frame::Control(msg) = first else {
            return Err(TransferError::Protocol(
                "first frame on TCP connection must be control message".to_string(),
            ));
        };

        match msg {
            WireMessage::Ping {
                device_id,
                device_name,
                tcp_port,
            } => {
                let verified_id = core_crypto::device_id_from_pubkey(&conn.peer_pubkey);
                if verified_id != device_id {
                    return Err(TransferError::Protocol(
                        "Ping device_id does not match Ed25519 identity".to_string(),
                    ));
                }

                conn.send_control(&WireMessage::Pong {
                    device_id: self.device_id(),
                    device_name: self.inner.device_name.clone(),
                    tcp_port: self.inner.tcp_port,
                })
                .await?;

                if device_id != self.device_id() {
                    let pubkey_hex = hex::encode(conn.peer_pubkey);
                    let is_trusted = self.inner.auto_trust_psk_peers.load(Ordering::Relaxed)
                        || self.inner.trusted.is_trusted(&device_id, &pubkey_hex);
                    let trusted_rule = self.inner.trusted.get_peer(&device_id);
                    self.inner.recent_peers.record(remote_addr.ip());
                    self.register_direct_peer(PeerInfo {
                        device_id,
                        device_name,
                        identity_pubkey_hex: pubkey_hex,
                        ip: remote_addr.ip().to_string(),
                        tcp_port,
                        is_trusted,
                        last_seen: now_unix(),
                        online: true,
                        alias: trusted_rule.as_ref().and_then(|r| r.alias.clone()),
                        pinned: trusted_rule.map(|r| r.pinned).unwrap_or(false),
                    });
                }
            }

            WireMessage::PairRequest {
                device_id,
                device_name,
                identity_pubkey_hex,
            } => {
                let verified_hex = hex::encode(conn.peer_pubkey);
                if verified_hex != identity_pubkey_hex.to_lowercase()
                    || core_crypto::device_id_from_pubkey(&conn.peer_pubkey) != device_id
                {
                    conn.send_control(&WireMessage::PairResult {
                        accepted: false,
                        peer_device_id: self.device_id(),
                        peer_name: self.inner.device_name.clone(),
                        identity_pubkey_hex: self.public_key_hex(),
                        message: "Identity key mismatch".to_string(),
                    })
                    .await?;
                    return Ok(());
                }

                let pin = self.inner.trusted.create_pending_pin(
                    device_id.clone(),
                    device_name.clone(),
                    verified_hex,
                );
                let _ = self.inner.events.send(TransferEvent::PairingPinDisplay {
                    peer_id: device_id,
                    peer_name: device_name,
                    pin,
                });
                conn.send_control(&WireMessage::PairChallenge {
                    peer_device_id: self.device_id(),
                    peer_name: self.inner.device_name.clone(),
                })
                .await?;
            }

            WireMessage::PairVerify {
                device_id, pin, ..
            } => {
                let verified_hex = hex::encode(conn.peer_pubkey);
                match self
                    .inner
                    .trusted
                    .verify_pending_pin(&device_id, &pin, &verified_hex)
                {
                    Ok(accepted) => {
                        let _ = self.inner.events.send(TransferEvent::PeerPaired {
                            peer_id: device_id,
                            peer_name: accepted.peer_name,
                        });
                        let _ = self
                            .inner
                            .events
                            .send(TransferEvent::PeersUpdated(self.inner.peers.list()));
                        conn.send_control(&WireMessage::PairResult {
                            accepted: true,
                            peer_device_id: self.device_id(),
                            peer_name: self.inner.device_name.clone(),
                            identity_pubkey_hex: self.public_key_hex(),
                            message: "Paired successfully".to_string(),
                        })
                        .await?;
                    }
                    Err(reason) => {
                        conn.send_control(&WireMessage::PairResult {
                            accepted: false,
                            peer_device_id: self.device_id(),
                            peer_name: self.inner.device_name.clone(),
                            identity_pubkey_hex: self.public_key_hex(),
                            message: reason,
                        })
                        .await?;
                    }
                }
            }

            WireMessage::StreamAttach {
                transfer_id,
                session_token,
            } => {
                let session_opt = self
                    .inner
                    .active_receives
                    .lock()
                    .await
                    .get(&transfer_id)
                    .cloned();
                let Some(session) = session_opt else {
                    conn.send_control(&WireMessage::StreamAttached {
                        ok: false,
                        message: Some("unknown transfer session".to_string()),
                    })
                    .await?;
                    return Ok(());
                };

                if conn.peer_pubkey != session.sender_pubkey
                    || session_token != session.session_token
                {
                    conn.send_control(&WireMessage::StreamAttached {
                        ok: false,
                        message: Some("unauthorized stream attach".to_string()),
                    })
                    .await?;
                    return Ok(());
                }

                conn.send_control(&WireMessage::StreamAttached {
                    ok: true,
                    message: None,
                })
                .await?;

                self.receive_chunks_loop(&mut conn, session).await?;
            }

            WireMessage::QuickText {
                transfer_id,
                sender_device_id,
                sender_name,
                text,
                timestamp,
            } => {
                let verified_id = core_crypto::device_id_from_pubkey(&conn.peer_pubkey);
                if verified_id != sender_device_id {
                    return Err(TransferError::Protocol(
                        "QuickText sender_device_id does not match Ed25519 identity".to_string(),
                    ));
                }
                if text.len() > MAX_QUICK_TEXT_BYTES {
                    return Err(TransferError::Protocol(
                        "QuickText exceeds 1 MB limit".to_string(),
                    ));
                }
                conn.send_control(&WireMessage::QuickTextAck {
                    transfer_id: transfer_id.clone(),
                })
                .await?;

                let total_bytes = text.len() as u64;
                let preview: String = text.chars().take(60).collect();
                let _ = self.inner.events.send(TransferEvent::QuickTextReceived {
                    transfer_id: transfer_id.clone(),
                    peer_id: sender_device_id,
                    peer_name: sender_name.clone(),
                    text: text.clone(),
                    timestamp,
                });
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferHistoryRecorded(TransferHistoryItem {
                        id: transfer_id,
                        direction: TransferDirection::Receive,
                        peer_name: sender_name,
                        file_name: format!("Ghi chú: {}", preview),
                        file_count: 1,
                        total_bytes,
                        avg_speed_mbps: 0.0,
                        verified_blake3: true,
                        status: TransferStatus::Completed,
                        timestamp,
                        saved_paths: Vec::new(),
                        is_clipboard: true,
                        quick_text: Some(text),
                    }));
            }

            WireMessage::BenchmarkPing { nonce } => {
                conn.send_control(&WireMessage::BenchmarkPong { nonce })
                    .await?;
                while let Ok(frame) = conn.recv_frame().await {
                    match frame {
                        Frame::Control(WireMessage::BenchmarkPing { nonce }) => {
                            conn.send_control(&WireMessage::BenchmarkPong { nonce })
                                .await?;
                        }
                        _ => break,
                    }
                }
            }

            WireMessage::BenchmarkSink { total_bytes } => {
                let started = Instant::now();
                let mut received: u64 = 0;
                while received < total_bytes {
                    match conn.recv_frame().await {
                        Ok(Frame::Benchmark(n)) => {
                            received = received.saturating_add(n as u64);
                        }
                        Ok(Frame::Control(WireMessage::TransferCancel { .. })) => break,
                        Err(TransferError::Io(e))
                            if e.kind() == std::io::ErrorKind::UnexpectedEof
                                || e.kind() == std::io::ErrorKind::ConnectionReset =>
                        {
                            break;
                        }
                        Err(e) => return Err(e),
                        _ => {
                            return Err(TransferError::Protocol(
                                "unexpected frame during BenchmarkSink".to_string(),
                            ));
                        }
                    }
                }
                conn.send_control(&WireMessage::BenchmarkAck {
                    received_bytes: received,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                })
                .await?;
            }

            WireMessage::SyncDelete {
                pair_id,
                sender_device_id,
                relative_path,
            } => {
                let verified_id = core_crypto::device_id_from_pubkey(&conn.peer_pubkey);
                let verified_hex = hex::encode(conn.peer_pubkey);
                let is_trusted = self.inner.auto_trust_psk_peers.load(Ordering::Relaxed)
                    || self
                        .inner
                        .trusted
                        .is_trusted(&sender_device_id, &verified_hex);
                if verified_id != sender_device_id
                    || !is_trusted
                    || sanitize_relative_path(&relative_path).is_err()
                {
                    conn.send_control(&WireMessage::SyncDeleteAck {
                        pair_id,
                        ok: false,
                    })
                    .await?;
                    return Ok(());
                }
                if let Some(handler) = self.inner.sync_handler.read().unwrap().clone() {
                    handler.on_sync_delete_received(&pair_id, &sender_device_id, &relative_path);
                }
                conn.send_control(&WireMessage::SyncDeleteAck {
                    pair_id,
                    ok: true,
                })
                .await?;
            }

            WireMessage::DeltaManifestRequest {
                pair_id,
                sender_device_id,
                relative_path,
                file_size: _,
                block_size,
            } => {
                let verified_id = core_crypto::device_id_from_pubkey(&conn.peer_pubkey);
                let verified_hex = hex::encode(conn.peer_pubkey);
                let is_trusted = self.inner.auto_trust_psk_peers.load(Ordering::Relaxed)
                    || self
                        .inner
                        .trusted
                        .is_trusted(&sender_device_id, &verified_hex);
                let dest_opt = if verified_id == sender_device_id
                    && is_trusted
                    && sanitize_relative_path(&relative_path).is_ok()
                {
                    let handler_opt = self.inner.sync_handler.read().unwrap().clone();
                    handler_opt.and_then(|h| {
                        h.resolve_dest_path(&pair_id, &sender_device_id, &relative_path, None)
                    })
                } else {
                    None
                };

                let resp = if let Some(dest) = dest_opt.filter(|p| p.is_file()) {
                    let bsize = block_size.max(64 * 1024).min(CHUNK_SIZE as u32 * 2);
                    let meta_len = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                    let blocks = tokio::task::spawn_blocking(move || {
                        compute_file_block_hashes(&dest, bsize)
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                    WireMessage::DeltaManifestResponse {
                        exists: true,
                        file_size: meta_len,
                        blocks,
                    }
                } else {
                    WireMessage::DeltaManifestResponse {
                        exists: false,
                        file_size: 0,
                        blocks: Vec::new(),
                    }
                };
                conn.send_control(&resp).await?;

                // Continue on the same encrypted stream to receive the subsequent TransferOffer
                let next_frame = match conn.recv_frame().await {
                    Ok(f) => f,
                    Err(TransferError::Io(e))
                        if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                    {
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                if let Frame::Control(WireMessage::TransferOffer {
                    transfer_id,
                    sender_device_id,
                    sender_name,
                    files,
                    chunk_size,
                    is_clipboard,
                    clipboard_mime,
                    parallel_streams,
                    is_app_update,
                    update_version,
                    update_sha256,
                    sync_pair_id,
                    sync_base_hash,
                    delta_reuse_chunks,
                }) = next_frame
                {
                    self.handle_transfer_offer(
                        &mut conn,
                        transfer_id,
                        sender_device_id,
                        sender_name,
                        files,
                        chunk_size,
                        is_clipboard,
                        clipboard_mime,
                        parallel_streams,
                        is_app_update,
                        update_version,
                        update_sha256,
                        sync_pair_id,
                        sync_base_hash,
                        delta_reuse_chunks,
                    )
                    .await?;
                }
            }

            WireMessage::TransferOffer {
                transfer_id,
                sender_device_id,
                sender_name,
                files,
                chunk_size,
                is_clipboard,
                clipboard_mime,
                parallel_streams,
                is_app_update,
                update_version,
                update_sha256,
                sync_pair_id,
                sync_base_hash,
                delta_reuse_chunks,
            } => {
                self.handle_transfer_offer(
                    &mut conn,
                    transfer_id,
                    sender_device_id,
                    sender_name,
                    files,
                    chunk_size,
                    is_clipboard,
                    clipboard_mime,
                    parallel_streams,
                    is_app_update,
                    update_version,
                    update_sha256,
                    sync_pair_id,
                    sync_base_hash,
                    delta_reuse_chunks,
                )
                .await?;
            }

            _ => {
                return Err(TransferError::Protocol(
                    "unexpected initial control frame".to_string(),
                ));
            }
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_transfer_offer(
        &self,
        conn: &mut EncryptedStream,
        transfer_id: String,
        sender_device_id: String,
        sender_name: String,
        files: Vec<FileOffer>,
        chunk_size: u32,
        is_clipboard: bool,
        clipboard_mime: Option<String>,
        parallel_streams: u8,
        is_app_update: bool,
        update_version: Option<String>,
        update_sha256: Option<String>,
        sync_pair_id: Option<String>,
        sync_base_hash: Option<String>,
        delta_reuse_chunks: Vec<u32>,
    ) -> Result<(), TransferError> {
        if files.is_empty() || chunk_size == 0 || chunk_size as usize > CHUNK_SIZE * 2 {
            conn.send_control(&WireMessage::TransferReject {
                transfer_id,
                reason: "Invalid transfer offer parameters".to_string(),
            })
            .await?;
            return Ok(());
        }

        let total_bytes: u64 = files.iter().map(|f| f.size).sum();
        if is_clipboard && total_bytes > MAX_CLIPBOARD_BYTES {
            conn.send_control(&WireMessage::TransferReject {
                transfer_id,
                reason: "Clipboard size exceeds limit".to_string(),
            })
            .await?;
            return Ok(());
        }

        if is_app_update {
            let valid_sha = update_sha256
                .as_deref()
                .map(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
                .unwrap_or(false);
            if files.len() != 1 || !valid_sha {
                conn.send_control(&WireMessage::TransferReject {
                    transfer_id,
                    reason: "Invalid app update metadata (expected single binary + SHA-256)"
                        .to_string(),
                })
                .await?;
                return Ok(());
            }
        }

        // Validate & sanitize every single path BEFORE accepting!
        let mut sanitized_paths = Vec::with_capacity(files.len());
        if !is_clipboard && !is_app_update {
            for f in &files {
                match sanitize_relative_path(&f.relative_path) {
                    Ok(rel) => sanitized_paths.push(rel),
                    Err(e) => {
                        conn.send_control(&WireMessage::TransferReject {
                            transfer_id,
                            reason: format!("Blocked unsafe path: {}", e),
                        })
                        .await?;
                        return Ok(());
                    }
                }
            }
        } else if is_app_update {
            sanitized_paths.push(PathBuf::from("ljruidrop.update.exe"));
        }

        let verified_hex = hex::encode(conn.peer_pubkey);
        let is_trusted = self.inner.auto_trust_psk_peers.load(Ordering::Relaxed)
            || self
                .inner
                .trusted
                .is_trusted(&sender_device_id, &verified_hex);
        if (is_app_update || sync_pair_id.is_some()) && !is_trusted {
            conn.send_control(&WireMessage::TransferReject {
                transfer_id,
                reason: "Operation requires trusted PSK + E2EE peer".to_string(),
            })
            .await?;
            return Ok(());
        }

        let mut sync_dests: Vec<PathBuf> = Vec::new();
        if let Some(ref pair_id) = sync_pair_id {
            let handler_opt = self.inner.sync_handler.read().unwrap().clone();
            let Some(handler) = handler_opt else {
                conn.send_control(&WireMessage::TransferReject {
                    transfer_id,
                    reason: "Live Folder Sync handler is not configured".to_string(),
                })
                .await?;
                return Ok(());
            };
            for rel in &sanitized_paths {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let Some(dest) = handler.resolve_dest_path(
                    pair_id,
                    &sender_device_id,
                    &rel_str,
                    sync_base_hash.as_deref(),
                ) else {
                    conn.send_control(&WireMessage::TransferReject {
                        transfer_id,
                        reason: "Sync pair not active or unauthorized".to_string(),
                    })
                    .await?;
                    return Ok(());
                };
                sync_dests.push(dest);
            }
        }

        let trusted_rule = self.inner.trusted.get_peer(&sender_device_id);
        let effective_auto_accept = trusted_rule
            .as_ref()
            .and_then(|tp| tp.auto_accept_override)
            .unwrap_or_else(|| self.inner.auto_accept.load(Ordering::Relaxed));
        let auto_accept =
            is_trusted && (is_app_update || sync_pair_id.is_some() || effective_auto_accept);

        let smart_rules_snapshot = self.inner.smart_rules.read().unwrap().clone();
        let mut rule_skip_indices: HashSet<u32> = HashSet::new();
        let mut rule_route_dirs: Vec<Option<PathBuf>> = vec![None; files.len()];
        let mut rule_auto_copy: Vec<bool> = vec![false; files.len()];
        if !is_clipboard && !is_app_update && sync_pair_id.is_none() && !smart_rules_snapshot.is_empty() {
            for (idx, f) in files.iter().enumerate() {
                if let Some(rule) = evaluate_smart_rule(&smart_rules_snapshot, &f.relative_path, f.size) {
                    match rule.action.as_str() {
                        "skip" => {
                            rule_skip_indices.insert(idx as u32);
                        }
                        "route_dir" if !rule.target_dir.trim().is_empty() => {
                            rule_route_dirs[idx] = Some(PathBuf::from(rule.target_dir.trim()));
                        }
                        "auto_copy_text" => {
                            rule_auto_copy[idx] = true;
                        }
                        _ => {}
                    }
                }
            }
            if rule_skip_indices.len() >= files.len() {
                conn.send_control(&WireMessage::TransferReject {
                    transfer_id,
                    reason: "Blocked by Smart Rule".to_string(),
                })
                .await?;
                return Ok(());
            }
        }

        let mut skipped_indices: Vec<u32> = rule_skip_indices.iter().copied().collect();
        skipped_indices.sort_unstable();
        if !auto_accept {
            let (tx, rx) = oneshot::channel();
            self.inner
                .pending_offers
                .lock()
                .await
                .insert(transfer_id.clone(), tx);

            let _ = self
                .inner
                .events
                .send(TransferEvent::IncomingOffer(IncomingOfferEvent {
                    transfer_id: transfer_id.clone(),
                    peer_id: sender_device_id.clone(),
                    peer_name: sender_name.clone(),
                    files: files.clone(),
                    total_bytes,
                    is_clipboard,
                    clipboard_mime: clipboard_mime.clone(),
                }));

            let decision = tokio::time::timeout(Duration::from_secs(120), rx)
                .await
                .ok()
                .and_then(|r| r.ok())
                .unwrap_or(OfferDecision {
                    accept: false,
                    skipped_file_indices: Vec::new(),
                });

            self.inner.pending_offers.lock().await.remove(&transfer_id);

            if !decision.accept {
                conn.send_control(&WireMessage::TransferReject {
                    transfer_id,
                    reason: "Receiver declined the transfer".to_string(),
                })
                .await?;
                return Ok(());
            }

            if !is_clipboard && !is_app_update {
                let mut dedup: HashSet<u32> = decision
                    .skipped_file_indices
                    .into_iter()
                    .filter(|&i| (i as usize) < files.len())
                    .collect();
                dedup.extend(rule_skip_indices);
                if dedup.len() >= files.len() {
                    conn.send_control(&WireMessage::TransferReject {
                        transfer_id,
                        reason: "Receiver deselected all files".to_string(),
                    })
                    .await?;
                    return Ok(());
                }
                skipped_indices = dedup.drain().collect();
                skipped_indices.sort_unstable();
            }
        }
        let skipped_set: HashSet<usize> = skipped_indices.iter().map(|&i| i as usize).collect();

        // Prepare receive targets (pre-allocate .part or load .meta for resume)
        let base_download_dir = if !is_app_update && !is_clipboard && sync_pair_id.is_none() {
            trusted_rule
                .as_ref()
                .and_then(|tp| tp.custom_download_dir.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| self.download_dir())
        } else {
            self.download_dir()
        };
        let download_dir = if is_app_update {
            resolve_update_staging_dir(&self.inner.app_data_dir)
        } else if !is_clipboard
            && sync_pair_id.is_none()
            && self.inner.organize_by_date.load(Ordering::Relaxed)
        {
            let dated = base_download_dir.join(today_date_folder());
            fs::create_dir_all(&dated)?;
            dated
        } else {
            base_download_dir
        };
        let mut targets = Vec::new();
        let mut completed_reply = Vec::with_capacity(files.len());
        let mut remaining_chunks: usize = 0;
        let mut already_bytes: u64 = 0;

        if is_clipboard {
            completed_reply.push(Vec::new());
            remaining_chunks = files[0].total_chunks as usize;
        } else {
            for (idx, (f, rel)) in files.iter().zip(sanitized_paths.into_iter()).enumerate() {
                if skipped_set.contains(&idx) {
                    completed_reply.push(Vec::new());
                    targets.push(FileReceiveTarget {
                        file_name: f.relative_path.clone(),
                        rel_path: rel,
                        sync_dest: None,
                        route_dir: None,
                        auto_copy_text: false,
                        delta_saved_bytes: 0,
                        part_path: PathBuf::new(),
                        meta_path: PathBuf::new(),
                        legacy_meta_path: PathBuf::new(),
                        size: f.size,
                        total_chunks: f.total_chunks,
                        skipped: true,
                        received_chunks: HashSet::new(),
                        chunk_blake3: HashMap::new(),
                    });
                    continue;
                }
                let sync_dest = sync_dests.get(idx).cloned();
                let route_dir = rule_route_dirs.get(idx).cloned().flatten();
                let auto_copy_text = rule_auto_copy.get(idx).copied().unwrap_or(false);
                let base_target = sync_dest
                    .clone()
                    .or_else(|| route_dir.as_ref().map(|d| d.join(&rel)))
                    .unwrap_or_else(|| download_dir.join(&rel));
                if let Some(parent) = base_target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let part_path = PathBuf::from(format!("{}.ljruidrop.part", base_target.display()));
                let meta_path = PathBuf::from(format!("{}.ljruipart", base_target.display()));
                let legacy_meta_path =
                    PathBuf::from(format!("{}.ljruidrop.meta", base_target.display()));

                let (mut received_chunks, mut chunk_blake3) = if part_path.exists()
                    && (meta_path.exists() || legacy_meta_path.exists())
                {
                    let part_c = part_path.clone();
                    let meta_c = meta_path.clone();
                    let legacy_c = legacy_meta_path.clone();
                    let expected_size = f.size;
                    let total_chunks = f.total_chunks;
                    tokio::task::spawn_blocking(move || {
                        verify_resume_checkpoint(
                            &part_c,
                            &meta_c,
                            &legacy_c,
                            expected_size,
                            chunk_size,
                            total_chunks,
                        )
                    })
                    .await
                    .map_err(|e| TransferError::Protocol(e.to_string()))?
                } else {
                    (HashSet::new(), HashMap::new())
                };

                // Pre-allocate .part file on disk so parallel chunk offsets can be written safely
                let part_c = part_path.clone();
                let size_c = f.size;
                tokio::task::spawn_blocking(move || -> std::io::Result<()> {
                    let file = OpenOptions::new()
                        .create(true)
                        .write(true)
                        .open(&part_c)?;
                    if file.metadata()?.len() != size_c {
                        file.set_len(size_c)?;
                    }
                    Ok(())
                })
                .await
                .map_err(|e| TransferError::Protocol(e.to_string()))??;

                // Block-level Delta Sync: copy unchanged 4 MB blocks from existing sync_dest into .part
                let mut delta_saved_bytes: u64 = 0;
                if idx == 0 && sync_pair_id.is_some() && !delta_reuse_chunks.is_empty() {
                    if let Some(ref existing_dest) = sync_dest {
                        if existing_dest.is_file() {
                            let src_existing = existing_dest.clone();
                            let dst_part = part_path.clone();
                            let reuse_list = delta_reuse_chunks.clone();
                            let exp_size = f.size;
                            let tot_chunks = f.total_chunks;
                            let csize = chunk_size;
                            let copied = tokio::task::spawn_blocking(move || {
                                copy_reused_delta_blocks(
                                    &src_existing,
                                    &dst_part,
                                    &reuse_list,
                                    exp_size,
                                    csize,
                                    tot_chunks,
                                )
                            })
                            .await
                            .map_err(|e| TransferError::Protocol(e.to_string()))??;
                            for (ci, hash_hex, bytes_len) in copied {
                                if received_chunks.insert(ci) {
                                    chunk_blake3.insert(ci, hash_hex);
                                    delta_saved_bytes = delta_saved_bytes.saturating_add(bytes_len);
                                }
                            }
                        }
                    }
                }

                for &ci in &received_chunks {
                    already_bytes += chunk_byte_len(f.size, ci, chunk_size) as u64;
                }

                remaining_chunks += (f.total_chunks as usize).saturating_sub(received_chunks.len());
                let mut done_vec: Vec<u32> = received_chunks.iter().copied().collect();
                done_vec.sort_unstable();
                completed_reply.push(done_vec);

                targets.push(FileReceiveTarget {
                    file_name: f.relative_path.clone(),
                    rel_path: rel,
                    sync_dest,
                    route_dir,
                    auto_copy_text,
                    delta_saved_bytes,
                    part_path,
                    meta_path,
                    legacy_meta_path,
                    size: f.size,
                    total_chunks: f.total_chunks,
                    skipped: false,
                    received_chunks,
                    chunk_blake3,
                });
            }
        }

        let accepted_files: Vec<&FileOffer> = files
            .iter()
            .enumerate()
            .filter(|(idx, _)| !skipped_set.contains(idx))
            .map(|(_, f)| f)
            .collect();
        let accepted_file_count = accepted_files.len().max(1);
        let accepted_total_bytes: u64 = if is_clipboard {
            total_bytes
        } else {
            accepted_files.iter().map(|f| f.size).sum()
        };

        let display_name = if is_app_update {
            format!(
                "Cập nhật LjruiDrop v{}",
                update_version.as_deref().unwrap_or("new")
            )
        } else if is_clipboard {
            if clipboard_mime
                .as_deref()
                .unwrap_or("")
                .starts_with("image/")
            {
                "Clipboard Image".to_string()
            } else {
                "Clipboard Text".to_string()
            }
        } else if accepted_files.len() == 1 {
            accepted_files[0].relative_path.clone()
        } else {
            format!(
                "{} (+{} mục)",
                accepted_files[0].relative_path,
                accepted_files.len() - 1
            )
        };

        let session_token = Uuid::new_v4().simple().to_string();
        let transfer_control = Arc::new(ActiveTransferControl::new());
        let session = Arc::new(ReceiveSessionState {
            transfer_id: transfer_id.clone(),
            session_token: session_token.clone(),
            sender_pubkey: conn.peer_pubkey,
            peer_id: sender_device_id.clone(),
            peer_name: sender_name.clone(),
            chunk_size,
            is_clipboard,
            is_app_update,
            update_sha256: update_sha256.clone(),
            sync_pair_id: sync_pair_id.clone(),
            sync_base_hash,
            display_name: display_name.clone(),
            file_count: accepted_file_count,
            total_bytes: accepted_total_bytes,
            download_dir: download_dir.clone(),
            control: transfer_control.clone(),
            done_notify: Notify::new(),
            inner: Mutex::new(ReceiveSessionInner {
                files: targets,
                clipboard_buf: if is_clipboard {
                    Some(vec![0u8; total_bytes as usize])
                } else {
                    None
                },
                remaining_chunks,
                speed: SpeedTracker::new(accepted_total_bytes, already_bytes),
                finalized: false,
                failed: None,
            }),
        });

        self.inner
            .active_controls
            .lock()
            .await
            .insert(transfer_id.clone(), transfer_control.clone());
        self.inner
            .active_receives
            .lock()
            .await
            .insert(transfer_id.clone(), session.clone());

        conn.send_control(&WireMessage::TransferAccept {
            transfer_id: transfer_id.clone(),
            session_token,
            completed_chunks: completed_reply,
            skipped_file_indices: skipped_indices,
        })
        .await?;

        // Wait for chunks: either directly on control stream or via parallel worker streams
        let use_parallel = !is_clipboard && parallel_streams > 1 && remaining_chunks > 1;
        let transfer_res: Result<(), TransferError> = if remaining_chunks == 0 {
            Ok(())
        } else if use_parallel {
            loop {
                {
                    let inner = session.inner.lock().await;
                    if inner.remaining_chunks == 0 {
                        break Ok(());
                    }
                    if let Some(ref err) = inner.failed {
                        break Err(TransferError::Protocol(err.clone()));
                    }
                }
                if transfer_control.is_cancelled() {
                    break Err(TransferError::Cancelled);
                }
                tokio::select! {
                    _ = session.done_notify.notified() => {}
                    frame = conn.recv_frame() => {
                        match frame {
                            Ok(Frame::Control(WireMessage::TransferCancel { .. })) => {
                                transfer_control.cancelled.store(true, Ordering::SeqCst);
                                transfer_control.pause_notify.notify_waiters();
                                break Err(TransferError::Cancelled);
                            }
                            Ok(Frame::Chunk(chunk)) => {
                                let fi = chunk.file_index;
                                let ci = chunk.chunk_index;
                                self.apply_received_chunk(&session, chunk).await?;
                                conn.send_control(&WireMessage::ChunkAck {
                                    file_index: fi,
                                    chunk_index: ci,
                                }).await?;
                            }
                            Err(e) => break Err(e),
                            _ => {}
                        }
                    }
                }
            }
        } else {
            self.receive_chunks_loop(conn, session.clone()).await
        };

        self.inner.active_receives.lock().await.remove(&transfer_id);
        self.inner.active_controls.lock().await.remove(&transfer_id);

        match transfer_res {
            Ok(()) => {
                let (saved_paths, avg_speed, clip_data) = self.finalize_receive(&session).await?;
                conn.send_control(&WireMessage::TransferComplete {
                    transfer_id: transfer_id.clone(),
                    ok: true,
                    error: None,
                })
                .await?;

                if is_app_update {
                    if let (Some(staged), Some(sha256)) =
                        (saved_paths.first().cloned(), update_sha256.clone())
                    {
                        let _ = self.inner.events.send(TransferEvent::AppUpdateReady {
                            peer_name: sender_name.clone(),
                            version: update_version
                                .clone()
                                .unwrap_or_else(|| "new".to_string()),
                            staged_path: staged,
                            sha256,
                        });
                    }
                }

                if let Some(ref pair_id) = sync_pair_id {
                    let delta_bytes = session.inner.lock().await.files.first().map(|f| f.delta_saved_bytes).unwrap_or(0);
                    for (f, saved) in files.iter().zip(saved_paths.iter()) {
                        let _ = self.inner.events.send(TransferEvent::SyncFileReceived {
                            pair_id: pair_id.clone(),
                            peer_id: sender_device_id.clone(),
                            rel_path: f.relative_path.clone(),
                            saved_path: saved.clone(),
                            delta_saved_bytes: delta_bytes,
                        });
                    }
                }

                if let Some(data) = clip_data {
                    let _ = self.inner.events.send(TransferEvent::ClipboardReceived {
                        transfer_id: transfer_id.clone(),
                        peer_id: sender_device_id.clone(),
                        peer_name: sender_name.clone(),
                        mime: clipboard_mime.unwrap_or_else(|| "text/plain".to_string()),
                        data,
                    });
                }

                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferProgress(TransferProgressEvent {
                        transfer_id: transfer_id.clone(),
                        direction: TransferDirection::Receive,
                        peer_id: sender_device_id,
                        peer_name: sender_name.clone(),
                        file_name: display_name.clone(),
                        file_count: accepted_file_count,
                        bytes_transferred: accepted_total_bytes,
                        total_bytes: accepted_total_bytes,
                        percent: 100.0,
                        speed_mbps: avg_speed,
                        eta_secs: 0,
                        status: TransferStatus::Completed,
                        error: None,
                        is_clipboard,
                    }));

                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferHistoryRecorded(TransferHistoryItem {
                        id: transfer_id,
                        direction: TransferDirection::Receive,
                        peer_name: sender_name,
                        file_name: display_name,
                        file_count: accepted_file_count,
                        total_bytes: accepted_total_bytes,
                        avg_speed_mbps: avg_speed,
                        verified_blake3: true,
                        status: TransferStatus::Completed,
                        timestamp: now_unix(),
                        saved_paths,
                        is_clipboard,
                        quick_text: None,
                    }));
                Ok(())
            }
            Err(err) => {
                let _ = conn
                    .send_control(&WireMessage::TransferComplete {
                        transfer_id: transfer_id.clone(),
                        ok: false,
                        error: Some(err.to_string()),
                    })
                    .await;
                let status = if matches!(err, TransferError::Cancelled) {
                    TransferStatus::Cancelled
                } else {
                    TransferStatus::Failed
                };
                let _ = self
                    .inner
                    .events
                    .send(TransferEvent::TransferProgress(TransferProgressEvent {
                        transfer_id,
                        direction: TransferDirection::Receive,
                        peer_id: sender_device_id,
                        peer_name: sender_name,
                        file_name: display_name,
                        file_count: files.len(),
                        bytes_transferred: 0,
                        total_bytes,
                        percent: 0.0,
                        speed_mbps: 0.0,
                        eta_secs: 0,
                        status,
                        error: Some(err.to_string()),
                        is_clipboard,
                    }));
                Err(err)
            }
        }
    }

    async fn receive_chunks_loop(
        &self,
        conn: &mut EncryptedStream,
        session: Arc<ReceiveSessionState>,
    ) -> Result<(), TransferError> {
        loop {
            if let Err(TransferError::Cancelled) = session.control.wait_if_paused().await {
                let _ = conn
                    .send_control(&WireMessage::TransferCancel {
                        transfer_id: session.transfer_id.clone(),
                    })
                    .await;
                return Err(TransferError::Cancelled);
            }
            if session.inner.lock().await.remaining_chunks == 0 {
                return Ok(());
            }

            let frame = match conn.recv_frame().await {
                Ok(f) => f,
                Err(TransferError::Io(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof
                        || e.kind() == std::io::ErrorKind::ConnectionReset =>
                {
                    // Worker streams close cleanly when sender finishes the queue
                    return Ok(());
                }
                Err(e) => {
                    session.inner.lock().await.failed = Some(e.to_string());
                    session.done_notify.notify_waiters();
                    return Err(e);
                }
            };

            match frame {
                Frame::Chunk(chunk) => {
                    let fi = chunk.file_index;
                    let ci = chunk.chunk_index;
                    if let Err(e) = self.apply_received_chunk(&session, chunk).await {
                        session.inner.lock().await.failed = Some(e.to_string());
                        session.done_notify.notify_waiters();
                        return Err(e);
                    }
                    session.control.wait_if_paused().await?;
                    conn.send_control(&WireMessage::ChunkAck {
                        file_index: fi,
                        chunk_index: ci,
                    })
                    .await?;
                }
                Frame::Control(WireMessage::TransferCancel { .. }) => {
                    session.control.cancelled.store(true, Ordering::SeqCst);
                    session.control.pause_notify.notify_waiters();
                    session.done_notify.notify_waiters();
                    return Err(TransferError::Cancelled);
                }
                _ => {
                    return Err(TransferError::Protocol(
                        "unexpected frame during chunk receive".to_string(),
                    ));
                }
            }
        }
    }

    async fn apply_received_chunk(
        &self,
        session: &Arc<ReceiveSessionState>,
        chunk: ChunkFrame,
    ) -> Result<(), TransferError> {
        let fi = chunk.file_index as usize;
        let ci = chunk.chunk_index;
        let raw = chunk.into_verified_raw()?;
        let raw_len = raw.len() as u64;
        let chunk_hash_hex = hex::encode(core_crypto::blake3_hash(&raw));
        let offset = ci as u64 * session.chunk_size as u64;

        if session.is_clipboard {
            let mut inner = session.inner.lock().await;
            let Some(ref mut buf) = inner.clipboard_buf else {
                return Err(TransferError::Protocol("missing clipboard buffer".to_string()));
            };
            let start = offset as usize;
            let end = start + raw.len();
            if end > buf.len() {
                return Err(TransferError::Protocol("clipboard chunk out of bounds".to_string()));
            }
            buf[start..end].copy_from_slice(&raw);
            inner.remaining_chunks = inner.remaining_chunks.saturating_sub(1);
            inner.speed.record(raw_len);
            if inner.remaining_chunks == 0 {
                session.done_notify.notify_waiters();
            }
            return Ok(());
        }

        // Lookup part file path without holding the mutex across blocking disk write
        let part_path = {
            let inner = session.inner.lock().await;
            let target = inner
                .files
                .get(fi)
                .ok_or_else(|| TransferError::Protocol("invalid file_index".to_string()))?;
            if target.skipped {
                return Err(TransferError::Protocol("received chunk for skipped file".to_string()));
            }
            if ci >= target.total_chunks {
                return Err(TransferError::Protocol("invalid chunk_index".to_string()));
            }
            target.part_path.clone()
        };

        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            let mut f = OpenOptions::new().write(true).open(&part_path)?;
            f.seek(SeekFrom::Start(offset))?;
            f.write_all(&raw)?;
            Ok(())
        })
        .await
        .map_err(|e| TransferError::Protocol(e.to_string()))??;

        let mut inner = session.inner.lock().await;
        let inserted = {
            let target = &mut inner.files[fi];
            if target.received_chunks.insert(ci) {
                target.chunk_blake3.insert(ci, chunk_hash_hex);
                let mut completed_sorted: Vec<u32> =
                    target.received_chunks.iter().copied().collect();
                completed_sorted.sort_unstable();
                let meta = ResumeMeta {
                    file_name: target.file_name.clone(),
                    file_size: target.size,
                    chunk_size: session.chunk_size,
                    completed_chunks: completed_sorted,
                    chunk_blake3: target.chunk_blake3.clone(),
                    updated_at: now_unix(),
                };
                if let Ok(json) = serde_json::to_string(&meta) {
                    write_checkpoint_atomic(&target.meta_path, json.as_bytes());
                }
                true
            } else {
                false
            }
        };
        if inserted {
            inner.remaining_chunks = inner.remaining_chunks.saturating_sub(1);
        }

        inner.speed.record(raw_len);
        let remaining = inner.remaining_chunks;
        if inner.speed.should_emit() {
            let ev = TransferProgressEvent {
                transfer_id: session.transfer_id.clone(),
                direction: TransferDirection::Receive,
                peer_id: session.peer_id.clone(),
                peer_name: session.peer_name.clone(),
                file_name: session.display_name.clone(),
                file_count: session.file_count,
                bytes_transferred: inner.speed.transferred,
                total_bytes: session.total_bytes,
                percent: inner.speed.percent(),
                speed_mbps: inner.speed.speed_mbps(),
                eta_secs: inner.speed.eta_secs(),
                status: if session.control.paused.load(Ordering::SeqCst) {
                    TransferStatus::Paused
                } else {
                    TransferStatus::InProgress
                },
                error: None,
                is_clipboard: false,
            };
            session.control.record_progress(&ev).await;
            let _ = self.inner.events.send(TransferEvent::TransferProgress(ev));
        }

        if remaining == 0 {
            session.done_notify.notify_waiters();
        }
        Ok(())
    }

    async fn finalize_receive(
        &self,
        session: &Arc<ReceiveSessionState>,
    ) -> Result<(Vec<String>, f64, Option<Vec<u8>>), TransferError> {
        let mut inner = session.inner.lock().await;
        if inner.finalized {
            return Ok((Vec::new(), inner.speed.avg_speed_mbps(), None));
        }
        inner.finalized = true;
        let avg_speed = inner.speed.avg_speed_mbps();

        if session.is_clipboard {
            let data = inner.clipboard_buf.take();
            return Ok((Vec::new(), avg_speed, data));
        }

        if session.is_app_update {
            let target = inner
                .files
                .first()
                .ok_or_else(|| TransferError::Protocol("missing app update target".to_string()))?;
            let _ = fs::remove_file(&target.meta_path);
            let _ = fs::remove_file(&target.legacy_meta_path);
            let expected = session
                .update_sha256
                .as_deref()
                .ok_or_else(|| TransferError::Protocol("missing expected SHA-256".to_string()))?;

            let staged_path = session.download_dir.join("ljruidrop.update.exe");
            if let Some(parent) = staged_path.parent() {
                fs::create_dir_all(parent)?;
            }
            if staged_path.exists() {
                let _ = fs::remove_file(&staged_path);
            }
            fs::rename(&target.part_path, &staged_path)?;

            let verify_path = staged_path.clone();
            let actual_sha = tokio::task::spawn_blocking(move || {
                core_crypto::sha256_file_hex(&verify_path)
            })
            .await
            .map_err(|e| TransferError::Protocol(e.to_string()))??;

            if !actual_sha.eq_ignore_ascii_case(expected) {
                let _ = fs::remove_file(&staged_path);
                return Err(TransferError::Protocol(format!(
                    "SHA-256 verification failed for app update (expected {}, got {})",
                    expected, actual_sha
                )));
            }

            return Ok((
                vec![staged_path.to_string_lossy().to_string()],
                avg_speed,
                None,
            ));
        }

        if let Some(ref pair_id) = session.sync_pair_id {
            let handler = self.inner.sync_handler.read().unwrap().clone();
            let mut saved_paths = Vec::with_capacity(inner.files.len());
            for target in &inner.files {
                if target.skipped {
                    continue;
                }
                let _ = fs::remove_file(&target.meta_path);
                let _ = fs::remove_file(&target.legacy_meta_path);
                let dest_path = target
                    .sync_dest
                    .clone()
                    .unwrap_or_else(|| session.download_dir.join(&target.rel_path));
                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let part_c = target.part_path.clone();
                let incoming_hash = tokio::task::spawn_blocking(move || compute_file_blake3(&part_c))
                    .await
                    .map_err(|e| TransferError::Protocol(e.to_string()))??;

                // Conflict detection: if existing file differs from incoming AND differs from sender's base hash
                if dest_path.is_file() {
                    let dest_c = dest_path.clone();
                    if let Ok(existing_hash) =
                        tokio::task::spawn_blocking(move || compute_file_blake3(&dest_c))
                            .await
                            .map_err(|e| TransferError::Protocol(e.to_string()))?
                    {
                        if existing_hash != incoming_hash {
                            let existing_hex = hex::encode(existing_hash);
                            let base_matches = session
                                .sync_base_hash
                                .as_deref()
                                .map(|b| b.eq_ignore_ascii_case(&existing_hex))
                                .unwrap_or(false);
                            if !base_matches {
                                let backup_path = build_conflict_backup_path(
                                    &dest_path,
                                    &session.peer_name,
                                    now_unix(),
                                );
                                if fs::rename(&dest_path, &backup_path).is_ok() {
                                    if let Some(ref h) = handler {
                                        let rel_str =
                                            target.rel_path.to_string_lossy().replace('\\', "/");
                                        h.on_sync_conflict(pair_id, &rel_str, &backup_path);
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(ref h) = handler {
                    let rel_str = target.rel_path.to_string_lossy().replace('\\', "/");
                    h.on_sync_file_received(
                        pair_id,
                        &rel_str,
                        &dest_path,
                        incoming_hash,
                        target.delta_saved_bytes,
                    );
                }
                fs::rename(&target.part_path, &dest_path)?;
                saved_paths.push(dest_path.to_string_lossy().to_string());
            }
            return Ok((saved_paths, avg_speed, None));
        }

        let mut saved_paths = Vec::with_capacity(inner.files.len());
        for target in &inner.files {
            if target.skipped {
                continue;
            }
            let _ = fs::remove_file(&target.meta_path);
            let _ = fs::remove_file(&target.legacy_meta_path);
            let dest_root = target.route_dir.as_deref().unwrap_or(&session.download_dir);
            let final_path = unique_dest_path(dest_root, &target.rel_path);
            if let Some(parent) = final_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::rename(&target.part_path, &final_path)?;
            if target.auto_copy_text && target.size <= 1024 * 1024 {
                if let Ok(raw) = fs::read(&final_path) {
                    if let Ok(text) = String::from_utf8(raw) {
                        if !text.trim().is_empty() {
                            let _ = self.inner.events.send(TransferEvent::SmartRuleAutoCopy {
                                file_name: target.file_name.clone(),
                                text,
                            });
                        }
                    }
                }
            }
            saved_paths.push(final_path.to_string_lossy().to_string());
        }

        Ok((saved_paths, avg_speed, None))
    }
}

/// Computes BLAKE3 hash of a file on disk.
pub fn compute_file_blake3(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(*hasher.finalize().as_bytes())
}

/// Builds a conflict backup path `.conflict-<peer_name>-<unix_ts>` preserving file extension.
pub fn build_conflict_backup_path(dest_path: &Path, peer_name: &str, unix_ts: u64) -> PathBuf {
    let safe_peer: String = peer_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string();
    let peer_tag = if safe_peer.is_empty() {
        "peer".to_string()
    } else {
        safe_peer.chars().take(24).collect()
    };
    let stem = dest_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let conflict_name = match dest_path.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{}.conflict-{}-{}.{}", stem, peer_tag, unix_ts, ext),
        _ => format!("{}.conflict-{}-{}", stem, peer_tag, unix_ts),
    };
    match dest_path.parent() {
        Some(parent) => parent.join(conflict_name),
        None => PathBuf::from(conflict_name),
    }
}

/// Removes `.ljruidrop.part`, `.ljruipart`, and `.ljruidrop.meta` files older than `max_age_days`.
pub fn cleanup_stale_part_files(download_dir: &Path, max_age_days: u64) -> usize {
    if !download_dir.exists() {
        return 0;
    }
    let cutoff = Duration::from_secs(max_age_days.saturating_mul(86_400));
    let mut removed = 0;

    for entry in WalkDir::new(download_dir).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        if !name.ends_with(".ljruidrop.part")
            && !name.ends_with(".ljruipart")
            && !name.ends_with(".ljruidrop.meta")
        {
            continue;
        }
        let is_stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .map(|age| age >= cutoff)
            .unwrap_or(false);
        if is_stale && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Returns today's date string (`YYYY-MM-DD`, UTC) using civil-from-days without external crate overhead.
pub fn today_date_folder() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Howard Hinnant's civil_from_days algorithm
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", year, m, d)
}

fn resolve_update_staging_dir(fallback_app_data_dir: &Path) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let probe = dir.join(".ljruidrop.writecheck");
            if fs::write(&probe, b"ok").is_ok() {
                let _ = fs::remove_file(&probe);
                return dir.to_path_buf();
            }
        }
    }
    let _ = fs::create_dir_all(fallback_app_data_dir);
    fallback_app_data_dir.to_path_buf()
}

fn compute_total_chunks(size: u64, chunk_size: u32) -> u32 {
    if size == 0 {
        0
    } else {
        size.div_ceil(chunk_size as u64) as u32
    }
}

fn write_checkpoint_atomic(meta_path: &Path, data: &[u8]) {
    let tmp_path = PathBuf::from(format!("{}.tmp", meta_path.display()));
    if fs::write(&tmp_path, data).is_ok() {
        if fs::rename(&tmp_path, meta_path).is_err() {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::write(meta_path, data);
        }
    } else {
        let _ = fs::write(meta_path, data);
    }
}

fn verify_resume_checkpoint(
    part_path: &Path,
    meta_path: &Path,
    legacy_meta_path: &Path,
    expected_size: u64,
    chunk_size: u32,
    total_chunks: u32,
) -> (HashSet<u32>, HashMap<u32, String>) {
    let meta_str = fs::read_to_string(meta_path)
        .or_else(|_| fs::read_to_string(legacy_meta_path))
        .ok();
    let Some(meta_str) = meta_str else {
        return (HashSet::new(), HashMap::new());
    };
    let Ok(meta) = serde_json::from_str::<ResumeMeta>(&meta_str) else {
        return (HashSet::new(), HashMap::new());
    };
    if meta.file_size != expected_size || meta.chunk_size != chunk_size || chunk_size == 0 {
        return (HashSet::new(), HashMap::new());
    }

    let Ok(mut part_file) = File::open(part_path) else {
        return (HashSet::new(), HashMap::new());
    };
    let Ok(part_meta) = part_file.metadata() else {
        return (HashSet::new(), HashMap::new());
    };
    let part_len = part_meta.len();

    let mut verified_chunks = HashSet::new();
    let mut verified_hashes = HashMap::new();
    let mut buf = vec![0u8; chunk_size as usize];

    for ci in meta.completed_chunks {
        if ci >= total_chunks {
            continue;
        }
        let Some(expected_hex) = meta.chunk_blake3.get(&ci) else {
            continue;
        };
        let len = chunk_byte_len(expected_size, ci, chunk_size);
        let offset = ci as u64 * chunk_size as u64;
        if offset + len as u64 > part_len {
            continue;
        }
        if part_file.seek(SeekFrom::Start(offset)).is_err() {
            continue;
        }
        if part_file.read_exact(&mut buf[..len]).is_err() {
            continue;
        }
        let actual_hex = hex::encode(core_crypto::blake3_hash(&buf[..len]));
        if actual_hex.eq_ignore_ascii_case(expected_hex) {
            verified_chunks.insert(ci);
            verified_hashes.insert(ci, actual_hex);
        }
    }

    (verified_chunks, verified_hashes)
}

fn chunk_byte_len(file_size: u64, chunk_index: u32, chunk_size: u32) -> usize {
    let offset = chunk_index as u64 * chunk_size as u64;
    if offset >= file_size {
        0
    } else {
        (file_size - offset).min(chunk_size as u64) as usize
    }
}

async fn read_chunk_blocking(
    path: PathBuf,
    file_size: u64,
    chunk_index: u32,
    chunk_size: u32,
) -> Result<Vec<u8>, TransferError> {
    let offset = chunk_index as u64 * chunk_size as u64;
    let len = chunk_byte_len(file_size, chunk_index, chunk_size);
    tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(&path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len];
        file.read_exact(&mut buf)?;
        Ok(buf)
    })
    .await
    .map_err(|e| TransferError::Protocol(e.to_string()))?
    .map_err(TransferError::Io)
}

/// Expands files & directories into `(absolute_path, relative_path, size)` without following symlinks.
fn expand_paths(paths: &[PathBuf]) -> Result<Vec<(PathBuf, String, u64)>, TransferError> {
    let mut out = Vec::new();
    for path in paths {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| TransferError::InvalidPath(path.display().to_string()))?;
            out.push((path.clone(), name.to_string(), meta.len()));
        } else if meta.is_dir() {
            let root_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| TransferError::InvalidPath(path.display().to_string()))?;
            for entry in WalkDir::new(path).follow_links(false) {
                let entry = entry.map_err(|e| TransferError::Protocol(e.to_string()))?;
                if entry.file_type().is_symlink() || !entry.file_type().is_file() {
                    continue;
                }
                let rel_inside = entry
                    .path()
                    .strip_prefix(path)
                    .map_err(|e| TransferError::Protocol(e.to_string()))?;
                let rel_str = format!(
                    "{}/{}",
                    root_name,
                    rel_inside.to_string_lossy().replace('\\', "/")
                );
                let size = entry
                    .metadata()
                    .map_err(|e| TransferError::Protocol(e.to_string()))?
                    .len();
                out.push((entry.path().to_path_buf(), rel_str, size));
            }
        }
    }
    Ok(out)
}

/// Orders batch files so small files (< 8 MB) are transferred before large ones.
pub fn sort_paths_by_priority(expanded: &mut [(PathBuf, String, u64)]) {
    expanded.sort_by_key(|(_, _, size)| (*size >= SMALL_FILE_PRIORITY_BYTES, *size));
}

/// Computes per-block BLAKE3 hex hashes (`block_size` bytes per block) for Delta Sync.
pub fn compute_file_block_hashes(
    path: &Path,
    block_size: u32,
) -> std::io::Result<Vec<DeltaBlockHash>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size == 0 || block_size == 0 {
        return Ok(Vec::new());
    }
    let total_blocks = compute_total_chunks(size, block_size);
    let mut out = Vec::with_capacity(total_blocks as usize);
    let mut buf = vec![0u8; block_size as usize];
    for bi in 0..total_blocks {
        let len = chunk_byte_len(size, bi, block_size);
        file.read_exact(&mut buf[..len])?;
        let hex_hash = hex::encode(core_crypto::blake3_hash(&buf[..len]));
        out.push(DeltaBlockHash {
            block_index: bi,
            blake3_hex: hex_hash,
        });
    }
    Ok(out)
}

/// Copies matching 4 MB blocks from existing destination file into `.ljruidrop.part` for Delta Sync.
fn copy_reused_delta_blocks(
    existing_dest: &Path,
    part_path: &Path,
    reuse_chunks: &[u32],
    expected_size: u64,
    chunk_size: u32,
    total_chunks: u32,
) -> std::io::Result<Vec<(u32, String, u64)>> {
    let mut src = File::open(existing_dest)?;
    let src_len = src.metadata()?.len();
    let mut dst = OpenOptions::new().write(true).open(part_path)?;
    let mut buf = vec![0u8; chunk_size as usize];
    let mut copied = Vec::new();

    for &ci in reuse_chunks {
        if ci >= total_chunks {
            continue;
        }
        let len = chunk_byte_len(expected_size, ci, chunk_size);
        let offset = ci as u64 * chunk_size as u64;
        if len == 0 || offset + len as u64 > src_len {
            continue;
        }
        src.seek(SeekFrom::Start(offset))?;
        src.read_exact(&mut buf[..len])?;
        dst.seek(SeekFrom::Start(offset))?;
        dst.write_all(&buf[..len])?;
        let hash_hex = hex::encode(core_crypto::blake3_hash(&buf[..len]));
        copied.push((ci, hash_hex, len as u64));
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    async fn create_paired_loopback_engines() -> (
        TransferEngine,
        TransferEngine,
        tempfile::TempDir,
        tempfile::TempDir,
    ) {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Alpha".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        cfg_a.auto_trust_psk_peers = false;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Beta".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;
        cfg_b.auto_trust_psk_peers = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();

        eng_a.register_direct_peer(PeerInfo {
            device_id: eng_b.device_id(),
            device_name: eng_b.device_name().to_string(),
            identity_pubkey_hex: eng_b.public_key_hex(),
            ip: "127.0.0.1".to_string(),
            tcp_port: eng_b.tcp_port(),
            is_trusted: false,
            last_seen: now_unix(),
            online: true,
            alias: None,
            pinned: false,
        });

        (eng_a, eng_b, dir_a, dir_b)
    }

    #[tokio::test]
    async fn loopback_tofu_pairing_and_file_transfer_roundtrip() {
        let (eng_a, eng_b, dir_a, _dir_b) = create_paired_loopback_engines().await;
        let mut rx_b = eng_b.subscribe();

        // 1. TOFU Pairing with 6-digit PIN
        eng_a.request_pairing(&eng_b.device_id()).await.unwrap();

        let pin = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(TransferEvent::PairingPinDisplay { pin, .. }) = rx_b.recv().await {
                    return pin;
                }
            }
        })
        .await
        .expect("receiver should emit PairingPinDisplay");
        assert_eq!(pin.len(), 6);

        // Wrong PIN fails
        assert!(eng_a.confirm_pairing(&eng_b.device_id(), "000000").await.is_err());

        // Correct PIN succeeds and trusts both peers
        eng_a.confirm_pairing(&eng_b.device_id(), &pin).await.unwrap();
        assert!(eng_a.is_peer_trusted(&eng_b.device_id()));
        assert!(eng_b.is_peer_trusted(&eng_a.device_id()));

        // 2. Send a nested folder + multi-MB file over 127.0.0.1 (auto-accepted because trusted)
        let send_folder = dir_a.path().join("project_bundle");
        fs::create_dir_all(send_folder.join("nested")).unwrap();
        let file1_bytes: Vec<u8> = (0..(5 * 1024 * 1024 + 137))
            .map(|i| (i % 251) as u8)
            .collect();
        let file2_bytes = b"LjruiDrop BLAKE3 + AES-256-GCM verified text payload!".to_vec();
        fs::write(send_folder.join("binary.bin"), &file1_bytes).unwrap();
        fs::write(send_folder.join("nested").join("readme.txt"), &file2_bytes).unwrap();

        eng_a
            .send_paths(&eng_b.device_id(), vec![send_folder])
            .await
            .expect("folder transfer should succeed");

        let recv_file1 = eng_b.download_dir().join("project_bundle").join("binary.bin");
        let recv_file2 = eng_b
            .download_dir()
            .join("project_bundle")
            .join("nested")
            .join("readme.txt");

        assert_eq!(fs::read(&recv_file1).unwrap(), file1_bytes);
        assert_eq!(fs::read(&recv_file2).unwrap(), file2_bytes);

        // 3. Test parallel multi-stream transfer (> 16 MB triggers 4 parallel TCP streams)
        let big_file = dir_a.path().join("big_20mb.dat");
        let big_bytes: Vec<u8> = (0..(20 * 1024 * 1024 + 512))
            .map(|i| ((i * 31) % 256) as u8)
            .collect();
        fs::write(&big_file, &big_bytes).unwrap();

        eng_a
            .send_paths(&eng_b.device_id(), vec![big_file])
            .await
            .expect("20 MB parallel transfer should succeed");

        let recv_big = eng_b.download_dir().join("big_20mb.dat");
        assert_eq!(
            core_crypto::blake3_hash(&fs::read(&recv_big).unwrap()),
            core_crypto::blake3_hash(&big_bytes)
        );

        // 4. Test encrypted clipboard transfer
        let clip_payload = b"Hello from PC-Alpha clipboard!".to_vec();
        eng_a
            .send_clipboard(
                &eng_b.device_id(),
                "text/plain".to_string(),
                clip_payload.clone(),
            )
            .await
            .expect("clipboard transfer should succeed");

        let received_clip = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(TransferEvent::ClipboardReceived { data, mime, .. }) = rx_b.recv().await
                {
                    return (mime, data);
                }
            }
        })
        .await
        .expect("receiver should emit ClipboardReceived");
        assert_eq!(received_clip.0, "text/plain");
        assert_eq!(received_clip.1, clip_payload);

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn loopback_zero_setup_psk_auto_trust_and_wrong_psk_rejection() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let dir_c = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Portable".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Portable".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        // Third peer with a different PSK (stranger on same LAN)
        let mut cfg_c = EngineConfig::new(
            "Stranger-LAN".to_string(),
            dir_c.path().join("data"),
            dir_c.path().join("downloads"),
        );
        cfg_c.tcp_port = 0;
        cfg_c.enable_discovery = false;
        cfg_c.psk = [0xABu8; 32];

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        let eng_c = TransferEngine::start(cfg_c).await.unwrap();

        eng_a.register_direct_peer(PeerInfo {
            device_id: eng_b.device_id(),
            device_name: eng_b.device_name().to_string(),
            identity_pubkey_hex: eng_b.public_key_hex(),
            ip: "127.0.0.1".to_string(),
            tcp_port: eng_b.tcp_port(),
            is_trusted: true,
            last_seen: now_unix(),
            online: true,
            alias: None,
            pinned: false,
        });
        eng_c.register_direct_peer(PeerInfo {
            device_id: eng_b.device_id(),
            device_name: eng_b.device_name().to_string(),
            identity_pubkey_hex: eng_b.public_key_hex(),
            ip: "127.0.0.1".to_string(),
            tcp_port: eng_b.tcp_port(),
            is_trusted: true,
            last_seen: now_unix(),
            online: true,
            alias: None,
            pinned: false,
        });

        // 1. Zero-setup file transfer succeeds immediately WITHOUT PIN pairing
        let src_file = dir_a.path().join("instant.txt");
        let payload = b"Zero-setup PSK auto-trusted transfer!".to_vec();
        fs::write(&src_file, &payload).unwrap();

        eng_a
            .send_paths(&eng_b.device_id(), vec![src_file.clone()])
            .await
            .expect("auto-trusted PSK transfer should succeed without PIN");
        assert_eq!(
            fs::read(eng_b.download_dir().join("instant.txt")).unwrap(),
            payload
        );

        // 2. Stranger with wrong PSK is rejected immediately during TCP handshake
        let stranger_file = dir_c.path().join("intruder.txt");
        fs::write(&stranger_file, b"unauthorized").unwrap();
        let res = eng_c
            .send_paths(&eng_b.device_id(), vec![stranger_file])
            .await;
        assert!(res.is_err(), "peer with mismatched PSK must be rejected");
        assert!(!eng_b.download_dir().join("intruder.txt").exists());

        eng_a.shutdown();
        eng_b.shutdown();
        eng_c.shutdown();
    }

    #[tokio::test]
    async fn loopback_direct_ip_ping_pong_connect_and_wrong_psk_rejection() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let dir_c = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Direct".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Direct".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let mut cfg_c = EngineConfig::new(
            "Intruder-Direct".to_string(),
            dir_c.path().join("data"),
            dir_c.path().join("downloads"),
        );
        cfg_c.tcp_port = 0;
        cfg_c.enable_discovery = false;
        cfg_c.psk = [0xCDu8; 32];

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        let eng_c = TransferEngine::start(cfg_c).await.unwrap();

        // Direct IP connect with matching PSK succeeds and registers both sides
        let peer = eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .expect("direct IP Ping/Pong should succeed with matching PSK");
        assert_eq!(peer.device_id, eng_b.device_id());
        assert_eq!(peer.device_name, "Laptop-Direct");
        assert!(peer.is_trusted);
        assert!(peer.online);
        assert!(eng_a.list_peers().iter().any(|p| p.device_id == eng_b.device_id()));

        // Receiver also learns about the initiator immediately on Ping
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(eng_b.list_peers().iter().any(|p| p.device_id == eng_a.device_id()));

        // Direct IP connect with wrong PSK is rejected immediately
        let bad = eng_c
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await;
        assert!(bad.is_err(), "direct IP connect with mismatched PSK must fail");

        // Invalid IP input is rejected cleanly
        assert!(eng_a.connect_direct_ip("not-an-ip").await.is_err());

        eng_a.shutdown();
        eng_b.shutdown();
        eng_c.shutdown();
    }

    #[tokio::test]
    async fn loopback_quick_text_roundtrip_and_organize_by_date() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Note".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Note".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;
        cfg_b.organize_by_date = true;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        let mut rx_b = eng_b.subscribe();

        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        // Empty note is rejected
        assert!(eng_a.send_quick_text(&eng_b.device_id(), "   ".to_string()).await.is_err());

        // Valid note/link roundtrip
        let note = "Check link https://example.com/ljruidrop-v1.3".to_string();
        eng_a
            .send_quick_text(&eng_b.device_id(), note.clone())
            .await
            .expect("quick text should succeed");

        let recv_text = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(TransferEvent::QuickTextReceived { text, .. }) = rx_b.recv().await {
                    return text;
                }
            }
        })
        .await
        .expect("receiver should emit QuickTextReceived");
        assert_eq!(recv_text, note);

        // File transfer with organize_by_date=true saves into YYYY-MM-DD subfolder
        let src = dir_a.path().join("dated_sample.txt");
        fs::write(&src, b"dated payload").unwrap();
        eng_a.send_paths(&eng_b.device_id(), vec![src]).await.unwrap();
        let expected_path = eng_b
            .download_dir()
            .join(today_date_folder())
            .join("dated_sample.txt");
        assert_eq!(fs::read(&expected_path).unwrap(), b"dated payload");

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn loopback_pause_resume_and_bandwidth_cap() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Pause".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        cfg_a.max_bandwidth_mbps = 25;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Pause".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        // 10 MB file (3 chunks of 4 MB) so we can pause & resume mid-flight
        let big = dir_a.path().join("pausable_10mb.bin");
        let payload: Vec<u8> = (0..(10 * 1024 * 1024)).map(|i| (i % 199) as u8).collect();
        fs::write(&big, &payload).unwrap();

        let mut rx_a = eng_a.subscribe();
        let eng_a_c = eng_a.clone();
        let peer_id = eng_b.device_id();
        let send_task = tokio::spawn(async move { eng_a_c.send_paths(&peer_id, vec![big]).await });

        // Wait for first TransferProgress to capture transfer_id
        let tid = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(TransferEvent::TransferProgress(ev)) = rx_a.recv().await {
                    return ev.transfer_id;
                }
            }
        })
        .await
        .expect("should receive transfer progress");

        assert!(eng_a.pause_transfer(&tid).await);
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(eng_a.resume_transfer(&tid).await);

        send_task.await.unwrap().expect("resumed transfer should complete");
        let recv = eng_b.download_dir().join("pausable_10mb.bin");
        assert_eq!(
            core_crypto::blake3_hash(&fs::read(&recv).unwrap()),
            core_crypto::blake3_hash(&payload)
        );

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[test]
    fn cleanup_stale_part_files_removes_old_and_keeps_normal() {
        let dir = tempdir().unwrap();
        let part_file = dir.path().join("broken.bin.ljruidrop.part");
        let meta_file = dir.path().join("broken.bin.ljruidrop.meta");
        let normal_file = dir.path().join("keep.txt");
        fs::write(&part_file, b"partial").unwrap();
        fs::write(&meta_file, b"{}").unwrap();
        fs::write(&normal_file, b"important").unwrap();

        // With max_age_days = 7, freshly created files are NOT deleted
        assert_eq!(cleanup_stale_part_files(dir.path(), 7), 0);
        assert!(part_file.exists());
        assert!(meta_file.exists());

        // With max_age_days = 0, stale .part and .meta ARE deleted, normal file is kept
        assert_eq!(cleanup_stale_part_files(dir.path(), 0), 2);
        assert!(!part_file.exists());
        assert!(!meta_file.exists());
        assert!(normal_file.exists());
    }

    #[tokio::test]
    async fn loopback_self_update_verifies_sha256_and_rejects_mismatch() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Updater".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Laptop-Target".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        let mut rx_b = eng_b.subscribe();

        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        let fake_exe = dir_a.path().join("ljruidrop_new.exe");
        let content = b"MZ-fake-portable-binary-payload-v1.3.0".to_vec();
        fs::write(&fake_exe, &content).unwrap();
        let good_sha = core_crypto::sha256_file_hex(&fake_exe).unwrap();

        // 1. Wrong SHA-256 must fail verification
        let bad_sha = "0".repeat(64);
        assert!(eng_a
            .send_app_update(
                &eng_b.device_id(),
                fake_exe.clone(),
                "1.3.0".to_string(),
                bad_sha
            )
            .await
            .is_err());

        // 2. Valid SHA-256 succeeds and emits AppUpdateReady
        eng_a
            .send_app_update(
                &eng_b.device_id(),
                fake_exe,
                "1.3.0".to_string(),
                good_sha.clone(),
            )
            .await
            .expect("valid app update should succeed");

        let (ver, staged, sha) = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(TransferEvent::AppUpdateReady {
                    version,
                    staged_path,
                    sha256,
                    ..
                }) = rx_b.recv().await
                {
                    return (version, staged_path, sha256);
                }
            }
        })
        .await
        .expect("receiver should emit AppUpdateReady");

        assert_eq!(ver, "1.3.0");
        assert_eq!(sha, good_sha);
        assert!(Path::new(&staged).is_file());
        let _ = fs::remove_file(&staged);

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn security_shield_counts_rejected_tcp_psk_handshakes() {
        let dir = tempdir().unwrap();
        let mut cfg = EngineConfig::new(
            "Shield-Host".to_string(),
            dir.path().join("data"),
            dir.path().join("downloads"),
        );
        cfg.tcp_port = 0;
        cfg.enable_discovery = false;

        let eng = TransferEngine::start(cfg).await.unwrap();
        let mut rx = eng.subscribe();

        // Intruder attempts TCP handshake with wrong PSK
        let intruder_id = DeviceIdentity::generate();
        let wrong_psk = [0xEEu8; 32];
        let stream = TcpStream::connect(("127.0.0.1", eng.tcp_port()))
            .await
            .unwrap();
        assert!(EncryptedStream::connect_and_handshake(stream, &intruder_id, &wrong_psk)
            .await
            .is_err());

        let stats = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(TransferEvent::SecurityShieldUpdated(s)) = rx.recv().await {
                    return s;
                }
            }
        })
        .await
        .expect("should emit SecurityShieldUpdated");

        assert_eq!(stats.rejected_tcp, 1);
        assert_eq!(stats.total_blocked, 1);
        assert_eq!(stats.last_blocked_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(eng.security_shield_stats().total_blocked, 1);

        eng.shutdown();
    }

    #[tokio::test]
    async fn verified_resume_checkpoint_recovers_good_chunks_and_retransfers_corrupted() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "PC-Sender".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "PC-Receiver".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        // 5 MB file -> 2 chunks (4 MB + 1 MB)
        let payload: Vec<u8> = (0..(5 * 1024 * 1024)).map(|i| (i % 251) as u8).collect();
        let src_file = dir_a.path().join("huge_resume.bin");
        fs::write(&src_file, &payload).unwrap();

        // Seed partial download on receiver: chunk 0 valid, chunk 1 corrupted
        let part_path = eng_b.download_dir().join("huge_resume.bin.ljruidrop.part");
        let cp_path = eng_b.download_dir().join("huge_resume.bin.ljruipart");
        let mut part_bytes = vec![0xAAu8; payload.len()];
        part_bytes[..CHUNK_SIZE].copy_from_slice(&payload[..CHUNK_SIZE]);
        fs::write(&part_path, &part_bytes).unwrap();

        let mut hashes = HashMap::new();
        hashes.insert(0, hex::encode(core_crypto::blake3_hash(&payload[..CHUNK_SIZE])));
        hashes.insert(1, hex::encode(core_crypto::blake3_hash(&payload[CHUNK_SIZE..])));

        let fake_meta = ResumeMeta {
            file_name: "huge_resume.bin".to_string(),
            file_size: payload.len() as u64,
            chunk_size: CHUNK_SIZE as u32,
            completed_chunks: vec![0, 1],
            chunk_blake3: hashes,
            updated_at: now_unix(),
        };
        fs::write(&cp_path, serde_json::to_string(&fake_meta).unwrap()).unwrap();

        let incomplete = eng_b.list_incomplete_transfers();
        assert_eq!(incomplete.len(), 1);
        assert_eq!(incomplete[0].file_name, "huge_resume.bin");

        // Resume transfer: chunk 0 is kept, chunk 1 fails BLAKE3 verification on disk and is re-sent
        eng_a
            .send_paths(&eng_b.device_id(), vec![src_file])
            .await
            .expect("resume transfer should repair corrupted chunk 1");

        let final_file = eng_b.download_dir().join("huge_resume.bin");
        assert_eq!(
            core_crypto::blake3_hash(&fs::read(&final_file).unwrap()),
            core_crypto::blake3_hash(&payload)
        );
        assert!(eng_b.list_incomplete_transfers().is_empty());

        // Also test discard_incomplete_transfer deletes both .ljruipart and .ljruidrop.part
        fs::write(&part_path, b"part").unwrap();
        fs::write(&cp_path, serde_json::to_string(&fake_meta).unwrap()).unwrap();
        eng_b.discard_incomplete_transfer(&cp_path).unwrap();
        assert!(!part_path.exists());
        assert!(!cp_path.exists());

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn hot_psk_swap_and_strict_tofu_pinning() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "Room-A".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Room-B".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();

        // Switch engine B to an isolated room passphrase
        eng_b.set_psk(core_crypto::derive_room_psk("secret-room-42"));
        assert!(eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .is_err());

        // Switch engine A to matching passphrase -> connects immediately
        eng_a.set_psk(core_crypto::derive_room_psk("secret-room-42"));
        let peer_b = eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .expect("matching room passphrase connects");
        assert!(peer_b.is_trusted);

        // Enable Strict TOFU -> unpinned peer becomes untrusted until pinned directly
        eng_a.set_auto_trust_psk_peers(false);
        assert!(!eng_a.list_peers()[0].is_trusted);
        eng_a.trust_peer_direct(&peer_b.device_id).unwrap();
        assert!(eng_a.list_peers()[0].is_trusted);
        assert_eq!(eng_a.list_trusted_peers().len(), 1);
        eng_a.remove_trusted_peer(&peer_b.device_id);
        assert!(!eng_a.list_peers()[0].is_trusted);

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn lan_benchmark_measures_rtt_and_ram_throughput_over_loopback() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new(
            "Bench-A".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Bench-B".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        let report = eng_a
            .run_lan_benchmark(&eng_b.device_id(), 16, 4)
            .await
            .expect("benchmark should succeed");
        assert_eq!(report.bytes_sent, 16 * 1024 * 1024);
        assert_eq!(report.streams_used, 4);
        assert!(report.throughput_mb_s > 0.0);
        assert!(report.latency_ms >= 0.0);
        assert!(!report.diagnosis.is_empty());

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn per_peer_rules_apply_custom_folder_and_auto_accept_override() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let custom_dir = dir_b.path().join("vip_folder");

        let mut cfg_a = EngineConfig::new(
            "Sender-A".to_string(),
            dir_a.path().join("data"),
            dir_a.path().join("downloads"),
        );
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;

        let mut cfg_b = EngineConfig::new(
            "Receiver-B".to_string(),
            dir_b.path().join("data"),
            dir_b.path().join("downloads"),
        );
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;
        cfg_b.auto_accept = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        let peer_a = eng_b
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_a.tcp_port()))
            .await
            .unwrap();
        eng_a
            .connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port()))
            .await
            .unwrap();

        eng_b
            .update_trusted_peer_rules(
                &peer_a.device_id,
                Some("My Laptop".to_string()),
                Some(custom_dir.to_string_lossy().to_string()),
                Some(true),
                true,
            )
            .unwrap();

        let peers_b = eng_b.list_peers();
        assert_eq!(peers_b[0].alias.as_deref(), Some("My Laptop"));
        assert!(peers_b[0].pinned);

        let src = dir_a.path().join("vip_doc.txt");
        fs::write(&src, b"per-peer custom folder content").unwrap();
        eng_a.send_paths(&eng_b.device_id(), vec![src]).await.unwrap();

        let expected = custom_dir.join("vip_doc.txt");
        assert_eq!(fs::read(&expected).unwrap(), b"per-peer custom folder content");

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn live_folder_sync_overwrites_target_and_triggers_echo_callback() {
        struct TestSyncHandler {
            pair_id: String,
            dest_root: PathBuf,
            echo_recorded: Arc<Mutex<Vec<(String, String)>>>,
        }
        impl SyncTargetHandler for TestSyncHandler {
            fn resolve_dest_path(
                &self,
                pair_id: &str,
                _peer_id: &str,
                rel_path: &str,
                _base_hash_hex: Option<&str>,
            ) -> Option<PathBuf> {
                if pair_id == self.pair_id {
                    Some(self.dest_root.join(rel_path))
                } else {
                    None
                }
            }
            fn on_sync_file_received(
                &self,
                pair_id: &str,
                rel_path: &str,
                _dest_path: &Path,
                _blake3_hash: [u8; 32],
                _delta_saved_bytes: u64,
            ) {
                if let Ok(mut g) = self.echo_recorded.try_lock() {
                    g.push((pair_id.to_string(), rel_path.to_string()));
                }
            }
        }

        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let sync_a = dir_a.path().join("sync_folder");
        let sync_b = dir_b.path().join("sync_folder");
        fs::create_dir_all(sync_a.join("sub")).unwrap();
        fs::create_dir_all(sync_b.join("sub")).unwrap();
        fs::write(sync_b.join("sub").join("note.txt"), b"old version").unwrap();

        let mut cfg_a = EngineConfig::new("SyncA".into(), dir_a.path().join("data"), dir_a.path().join("dl"));
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        let mut cfg_b = EngineConfig::new("SyncB".into(), dir_b.path().join("data"), dir_b.path().join("dl"));
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a.connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port())).await.unwrap();

        let echo_recorded = Arc::new(Mutex::new(Vec::new()));
        eng_b.set_sync_handler(Arc::new(TestSyncHandler {
            pair_id: "pair-1".to_string(),
            dest_root: sync_b.clone(),
            echo_recorded: echo_recorded.clone(),
        }));

        let src_file = sync_a.join("sub").join("note.txt");
        fs::write(&src_file, b"updated v2 content").unwrap();
        eng_a
            .send_sync_file(&eng_b.device_id(), "pair-1", &sync_a, &src_file, None)
            .await
            .expect("sync file transfer should succeed");

        assert_eq!(fs::read(sync_b.join("sub").join("note.txt")).unwrap(), b"updated v2 content");
        assert_eq!(echo_recorded.lock().await.len(), 1);

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn live_folder_sync_conflict_backup_and_delete_propagation() {
        struct ConflictSyncHandler {
            pair_id: String,
            dest_root: PathBuf,
            conflicts: Arc<Mutex<Vec<(String, PathBuf)>>>,
            deletes: Arc<Mutex<Vec<String>>>,
        }
        impl SyncTargetHandler for ConflictSyncHandler {
            fn resolve_dest_path(
                &self,
                pair_id: &str,
                _peer_id: &str,
                rel_path: &str,
                _base_hash_hex: Option<&str>,
            ) -> Option<PathBuf> {
                (pair_id == self.pair_id).then(|| self.dest_root.join(rel_path))
            }
            fn on_sync_file_received(
                &self,
                _pair_id: &str,
                _rel_path: &str,
                _dest_path: &Path,
                _blake3_hash: [u8; 32],
                _delta_saved_bytes: u64,
            ) {
            }
            fn on_sync_conflict(&self, _pair_id: &str, rel_path: &str, backup_path: &Path) {
                if let Ok(mut g) = self.conflicts.try_lock() {
                    g.push((rel_path.to_string(), backup_path.to_path_buf()));
                }
            }
            fn on_sync_delete_received(&self, pair_id: &str, _peer_id: &str, rel_path: &str) {
                if pair_id == self.pair_id {
                    let _ = fs::remove_file(self.dest_root.join(rel_path));
                    if let Ok(mut g) = self.deletes.try_lock() {
                        g.push(rel_path.to_string());
                    }
                }
            }
        }

        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let sync_a = dir_a.path().join("sync");
        let sync_b = dir_b.path().join("sync");
        fs::create_dir_all(&sync_a).unwrap();
        fs::create_dir_all(&sync_b).unwrap();

        let base_hex = hex::encode(core_crypto::blake3_hash(b"v1-common"));
        let dest_doc = sync_b.join("doc.txt");
        fs::write(&dest_doc, b"v2-from-B-offline").unwrap();

        let mut cfg_a = EngineConfig::new("PeerA".into(), dir_a.path().join("data"), dir_a.path().join("dl"));
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        let mut cfg_b = EngineConfig::new("PeerB".into(), dir_b.path().join("data"), dir_b.path().join("dl"));
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a.connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port())).await.unwrap();

        let conflicts = Arc::new(Mutex::new(Vec::new()));
        let deletes = Arc::new(Mutex::new(Vec::new()));
        eng_b.set_sync_handler(Arc::new(ConflictSyncHandler {
            pair_id: "pair-c".to_string(),
            dest_root: sync_b.clone(),
            conflicts: conflicts.clone(),
            deletes: deletes.clone(),
        }));

        // Both sides modified from v1-common -> conflict backup created for PeerB's edit
        let src_doc = sync_a.join("doc.txt");
        fs::write(&src_doc, b"v2-from-A").unwrap();
        eng_a
            .send_sync_file(&eng_b.device_id(), "pair-c", &sync_a, &src_doc, Some(base_hex))
            .await
            .unwrap();

        assert_eq!(fs::read(&dest_doc).unwrap(), b"v2-from-A");
        let conflict_list = conflicts.lock().await;
        assert_eq!(conflict_list.len(), 1);
        assert!(conflict_list[0].1.to_string_lossy().contains(".conflict-PeerA-"));
        assert_eq!(fs::read(&conflict_list[0].1).unwrap(), b"v2-from-B-offline");
        drop(conflict_list);

        // Clean fast-forward when base_hash matches disk -> NO new conflict
        let base_v2_hex = hex::encode(core_crypto::blake3_hash(b"v2-from-A"));
        fs::write(&src_doc, b"v3-from-A").unwrap();
        eng_a
            .send_sync_file(&eng_b.device_id(), "pair-c", &sync_a, &src_doc, Some(base_v2_hex))
            .await
            .unwrap();
        assert_eq!(fs::read(&dest_doc).unwrap(), b"v3-from-A");
        assert_eq!(conflicts.lock().await.len(), 1);

        // Sync delete removes target file on PeerB
        eng_a
            .send_sync_delete(&eng_b.device_id(), "pair-c", "doc.txt")
            .await
            .unwrap();
        assert!(!dest_doc.exists());
        assert_eq!(deletes.lock().await.as_slice(), &["doc.txt"]);

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn selective_file_accept_skips_deselected_files() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();

        let mut cfg_a = EngineConfig::new("SelA".into(), dir_a.path().join("data"), dir_a.path().join("dl"));
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        let mut cfg_b = EngineConfig::new("SelB".into(), dir_b.path().join("data"), dir_b.path().join("dl"));
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;
        cfg_b.auto_accept = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a.connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port())).await.unwrap();

        let f0 = dir_a.path().join("a_keep.txt");
        let f1 = dir_a.path().join("b_skip.txt");
        let f2 = dir_a.path().join("c_keep.txt");
        fs::write(&f0, b"keep-0").unwrap();
        fs::write(&f1, b"skip-1").unwrap();
        fs::write(&f2, b"keep-2").unwrap();

        let mut rx = eng_b.subscribe();
        let eng_b_c = eng_b.clone();
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                if let TransferEvent::IncomingOffer(offer) = ev {
                    assert_eq!(offer.files.len(), 3);
                    eng_b_c.respond_to_offer(&offer.transfer_id, true, vec![1]).await;
                    break;
                }
            }
        });

        eng_a
            .send_paths(&eng_b.device_id(), vec![f0, f1, f2])
            .await
            .expect("selective transfer should succeed");

        assert_eq!(fs::read(eng_b.download_dir().join("a_keep.txt")).unwrap(), b"keep-0");
        assert!(!eng_b.download_dir().join("b_skip.txt").exists());
        assert_eq!(fs::read(eng_b.download_dir().join("c_keep.txt")).unwrap(), b"keep-2");

        eng_a.shutdown();
        eng_b.shutdown();
    }

    #[tokio::test]
    async fn adaptive_parallel_streams_scales_with_link_and_benchmark() {
        let dir = tempdir().unwrap();
        let mut cfg = EngineConfig::new("Adapt".into(), dir.path().join("data"), dir.path().join("dl"));
        cfg.tcp_port = 0;
        cfg.enable_discovery = false;
        let eng = TransferEngine::start(cfg).await.unwrap();

        assert_eq!(eng.preferred_parallel_streams(), 4);
        assert_eq!(eng.adapt_parallel_streams_from_link(72, true), 2);
        assert_eq!(eng.adapt_parallel_streams_from_link(433, true), 4);
        assert_eq!(eng.adapt_parallel_streams_from_link(1000, false), 6);
        assert_eq!(eng.adapt_parallel_streams_from_link(2500, false), 8);

        assert_eq!(eng.adapt_parallel_streams_from_benchmark(12.0), 2);
        assert_eq!(eng.adapt_parallel_streams_from_benchmark(55.0), 4);
        assert_eq!(eng.adapt_parallel_streams_from_benchmark(110.0), 6);
        assert_eq!(eng.adapt_parallel_streams_from_benchmark(240.0), 8);

        eng.shutdown();
    }

    #[test]
    fn priority_queue_sorts_small_files_before_large_files() {
        let mut items = vec![
            (PathBuf::from("video.mkv"), "video.mkv".to_string(), 50 * 1024 * 1024),
            (PathBuf::from("notes.txt"), "notes.txt".to_string(), 1024),
            (PathBuf::from("iso.img"), "iso.img".to_string(), 9 * 1024 * 1024),
            (PathBuf::from("photo.jpg"), "photo.jpg".to_string(), 2 * 1024 * 1024),
        ];
        sort_paths_by_priority(&mut items);
        let names: Vec<&str> = items.iter().map(|(_, n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["notes.txt", "photo.jpg", "iso.img", "video.mkv"]);
    }

    #[test]
    fn smart_rules_filter_extensions_and_size_bounds() {
        let rules = vec![
            SmartRuleConfig {
                id: "r1".into(),
                name: "Skip tmp".into(),
                enabled: true,
                extension_filter: "*.tmp, .log".into(),
                min_size_mb: None,
                max_size_mb: None,
                action: "skip".into(),
                target_dir: String::new(),
            },
            SmartRuleConfig {
                id: "r2".into(),
                name: "Route big videos".into(),
                enabled: true,
                extension_filter: ".mp4,.mkv".into(),
                min_size_mb: Some(10),
                max_size_mb: None,
                action: "route_dir".into(),
                target_dir: "D:\\Videos".into(),
            },
        ];
        assert_eq!(
            evaluate_smart_rule(&rules, "debug.log", 500).map(|r| r.id.as_str()),
            Some("r1")
        );
        assert!(evaluate_smart_rule(&rules, "small.mp4", 2 * 1024 * 1024).is_none());
        assert_eq!(
            evaluate_smart_rule(&rules, "clip.MP4", 25 * 1024 * 1024).map(|r| r.id.as_str()),
            Some("r2")
        );
    }

    #[tokio::test]
    async fn delta_block_level_sync_reuses_unchanged_4mb_blocks_on_32mb_file() {
        struct DeltaSyncHandler {
            pair_id: String,
            dest_root: PathBuf,
            saved_bytes: Arc<Mutex<Vec<u64>>>,
        }
        impl SyncTargetHandler for DeltaSyncHandler {
            fn resolve_dest_path(
                &self,
                pair_id: &str,
                _peer_id: &str,
                rel_path: &str,
                _base_hash_hex: Option<&str>,
            ) -> Option<PathBuf> {
                (pair_id == self.pair_id).then(|| self.dest_root.join(rel_path))
            }
            fn on_sync_file_received(
                &self,
                _pair_id: &str,
                _rel_path: &str,
                _dest_path: &Path,
                _blake3_hash: [u8; 32],
                delta_saved_bytes: u64,
            ) {
                if let Ok(mut g) = self.saved_bytes.try_lock() {
                    g.push(delta_saved_bytes);
                }
            }
        }

        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        let sync_a = dir_a.path().join("sync");
        let sync_b = dir_b.path().join("sync");
        fs::create_dir_all(&sync_a).unwrap();
        fs::create_dir_all(&sync_b).unwrap();

        // 36 MB file (9 chunks of 4 MB) — modify only chunk 4
        let total_len = 36 * 1024 * 1024;
        let mut data_b = vec![0x33u8; total_len];
        for (i, b) in data_b.iter_mut().enumerate() {
            *b = (i % 241) as u8;
        }
        let mut data_a = data_b.clone();
        for b in &mut data_a[4 * CHUNK_SIZE..5 * CHUNK_SIZE] {
            *b ^= 0xFF;
        }

        let dest_file = sync_b.join("huge_36mb.bin");
        let src_file = sync_a.join("huge_36mb.bin");
        fs::write(&dest_file, &data_b).unwrap();
        fs::write(&src_file, &data_a).unwrap();
        let base_hex = hex::encode(core_crypto::blake3_hash(&data_b));

        let mut cfg_a = EngineConfig::new("DeltaA".into(), dir_a.path().join("data"), dir_a.path().join("dl"));
        cfg_a.tcp_port = 0;
        cfg_a.enable_discovery = false;
        let mut cfg_b = EngineConfig::new("DeltaB".into(), dir_b.path().join("data"), dir_b.path().join("dl"));
        cfg_b.tcp_port = 0;
        cfg_b.enable_discovery = false;

        let eng_a = TransferEngine::start(cfg_a).await.unwrap();
        let eng_b = TransferEngine::start(cfg_b).await.unwrap();
        eng_a.connect_direct_ip(&format!("127.0.0.1:{}", eng_b.tcp_port())).await.unwrap();

        let saved_bytes = Arc::new(Mutex::new(Vec::new()));
        eng_b.set_sync_handler(Arc::new(DeltaSyncHandler {
            pair_id: "pair-delta".to_string(),
            dest_root: sync_b.clone(),
            saved_bytes: saved_bytes.clone(),
        }));

        eng_a
            .send_sync_file(&eng_b.device_id(), "pair-delta", &sync_a, &src_file, Some(base_hex))
            .await
            .expect("delta sync should succeed");

        assert_eq!(
            compute_file_blake3(&dest_file).unwrap(),
            core_crypto::blake3_hash(&data_a)
        );
        // 8 of 9 chunks (32 MB) were identical and reused directly from disk
        let recorded = saved_bytes.lock().await;
        assert_eq!(recorded.as_slice(), &[8 * CHUNK_SIZE as u64]);

        eng_a.shutdown();
        eng_b.shutdown();
    }
}
