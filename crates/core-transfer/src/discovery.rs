use crate::pairing::TrustedPeerStore;
use core_crypto::stealth::{sign_beacon, verify_beacon, DiscoveryBeacon};
use core_crypto::DeviceIdentity;
use if_addrs::IfAddr;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::{watch, Notify};

pub const BEACON_INTERVAL_SECS: u64 = 2;
pub const PEER_OFFLINE_SECS: u64 = 8;
pub const MULTICAST_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 47, 82);
const MAX_RECENT_PEERS: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerInfo {
    pub device_id: String,
    pub device_name: String,
    pub identity_pubkey_hex: String,
    pub ip: String,
    pub tcp_port: u16,
    pub is_trusted: bool,
    pub last_seen: u64,
    pub online: bool,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone)]
pub struct PeerRegistry {
    peers: Arc<RwLock<HashMap<String, PeerInfo>>>,
    trusted: TrustedPeerStore,
    auto_trust_psk_peers: Arc<AtomicBool>,
}

impl PeerRegistry {
    pub fn new(trusted: TrustedPeerStore, auto_trust_psk_peers: Arc<AtomicBool>) -> Self {
        Self {
            peers: Arc::new(RwLock::new(HashMap::new())),
            trusted,
            auto_trust_psk_peers,
        }
    }

    pub fn clear(&self) {
        self.peers.write().unwrap().clear();
    }

    pub fn upsert(&self, beacon: DiscoveryBeacon, ip: IpAddr, now_unix: u64) {
        let is_trusted = self.auto_trust_psk_peers.load(Ordering::Relaxed)
            || self
                .trusted
                .is_trusted(&beacon.device_id, &beacon.identity_pubkey_hex);
        let rule = self.trusted.get_peer(&beacon.device_id);
        let mut guard = self.peers.write().unwrap();
        guard.insert(
            beacon.device_id.clone(),
            PeerInfo {
                device_id: beacon.device_id,
                device_name: beacon.device_name,
                identity_pubkey_hex: beacon.identity_pubkey_hex,
                ip: ip.to_string(),
                tcp_port: beacon.tcp_port,
                is_trusted,
                last_seen: now_unix,
                online: true,
                alias: rule.as_ref().and_then(|r| r.alias.clone()),
                pinned: rule.map(|r| r.pinned).unwrap_or(false),
            },
        );
    }

    pub fn register_direct(&self, mut peer: PeerInfo) {
        if let Some(rule) = self.trusted.get_peer(&peer.device_id) {
            peer.alias = rule.alias;
            peer.pinned = rule.pinned;
        }
        let mut guard = self.peers.write().unwrap();
        guard.insert(peer.device_id.clone(), peer);
    }

    pub fn refresh_trust_and_liveness(&self, now_unix: u64) -> Vec<PeerInfo> {
        let mut guard = self.peers.write().unwrap();
        for peer in guard.values_mut() {
            peer.is_trusted = self.auto_trust_psk_peers.load(Ordering::Relaxed)
                || self
                    .trusted
                    .is_trusted(&peer.device_id, &peer.identity_pubkey_hex);
            peer.online = now_unix.saturating_sub(peer.last_seen) <= PEER_OFFLINE_SECS;
            if let Some(rule) = self.trusted.get_peer(&peer.device_id) {
                peer.alias = rule.alias;
                peer.pinned = rule.pinned;
            } else {
                peer.alias = None;
                peer.pinned = false;
            }
        }
        // Keep recently-seen or trusted peers visible; drop stale untrusted peers after 30s
        guard.retain(|_, p| p.online || p.is_trusted || now_unix.saturating_sub(p.last_seen) < 30);
        let mut list: Vec<PeerInfo> = guard.values().cloned().collect();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.online.cmp(&a.online))
                .then_with(|| b.is_trusted.cmp(&a.is_trusted))
                .then_with(|| {
                    let na = a.alias.as_deref().unwrap_or(&a.device_name);
                    let nb = b.alias.as_deref().unwrap_or(&b.device_name);
                    na.cmp(nb)
                })
        });
        list
    }

    pub fn get(&self, device_id: &str) -> Option<PeerInfo> {
        self.peers.read().unwrap().get(device_id).cloned()
    }

    pub fn list(&self) -> Vec<PeerInfo> {
        self.refresh_trust_and_liveness(now_unix())
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct RecentPeersStore {
    path: PathBuf,
    ips: Arc<RwLock<Vec<String>>>,
}

impl RecentPeersStore {
    pub fn load(path: &Path) -> Self {
        let loaded = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            ips: Arc::new(RwLock::new(loaded)),
        }
    }

    pub fn record(&self, ip: IpAddr) {
        let IpAddr::V4(v4) = ip else {
            return;
        };
        if v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() || v4.is_multicast() {
            return;
        }
        let ip_str = v4.to_string();
        let snapshot = {
            let mut guard = self.ips.write().unwrap();
            if guard.first().map(String::as_str) == Some(ip_str.as_str()) {
                return;
            }
            guard.retain(|existing| existing != &ip_str);
            guard.insert(0, ip_str);
            guard.truncate(MAX_RECENT_PEERS);
            guard.clone()
        };
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let _ = fs::write(&self.path, json);
        }
    }

    pub fn list_ipv4(&self) -> Vec<Ipv4Addr> {
        self.ips
            .read()
            .unwrap()
            .iter()
            .filter_map(|s| s.parse::<Ipv4Addr>().ok())
            .collect()
    }
}

/// Returns `(local_ip, subnet_broadcast_ip)` for every non-loopback, non-link-local IPv4 NIC.
pub fn list_local_ipv4_interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    for iface in ifaces {
        if iface.is_loopback() {
            continue;
        }
        if let IfAddr::V4(v4) = iface.addr {
            let ip = v4.ip;
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
                continue;
            }
            let broadcast = v4
                .broadcast
                .filter(|b| !b.is_unspecified())
                .unwrap_or_else(|| {
                    let ip_u32 = u32::from(ip);
                    let mask_u32 = u32::from(v4.netmask);
                    Ipv4Addr::from((ip_u32 & mask_u32) | !mask_u32)
                });
            if seen.insert((ip, broadcast)) {
                result.push((ip, broadcast));
            }
        }
    }

    result
}

fn lan_ip_sort_rank(ip: Ipv4Addr) -> u8 {
    let [a, b, _, _] = ip.octets();
    if a == 192 && b == 168 {
        0
    } else if a == 10 {
        1
    } else if a == 172 && (16..=31).contains(&b) {
        2
    } else {
        3
    }
}

/// Lists local IPv4 LAN addresses sorted with RFC1918 home/office LAN IPs first.
pub fn list_local_lan_ips() -> Vec<String> {
    let mut ips: Vec<Ipv4Addr> = list_local_ipv4_interfaces()
        .into_iter()
        .map(|(ip, _)| ip)
        .collect();
    ips.sort_by_key(|ip| (lan_ip_sort_rank(*ip), *ip));
    ips.dedup();
    ips.into_iter().map(|ip| ip.to_string()).collect()
}

fn same_subnet(candidate: Ipv4Addr, local_ip: Ipv4Addr, local_bcast: Ipv4Addr) -> bool {
    let mask: u32 = if local_bcast == Ipv4Addr::BROADCAST || local_bcast == local_ip {
        0xFFFF_FF00
    } else {
        let diff_bits = 32 - (u32::from(local_ip) ^ u32::from(local_bcast)).leading_zeros();
        let host_bits = if local_bcast.octets()[3] == 255 {
            diff_bits.max(8)
        } else {
            diff_bits.max(u32::from(local_bcast).trailing_ones())
        };
        if host_bits >= 32 {
            0xFFFF_FF00
        } else {
            !((1u32 << host_bits) - 1)
        }
    };
    (u32::from(candidate) & mask) == (u32::from(local_ip) & mask)
}

/// Resolves a peer's real LAN IP from HMAC-verified `advertised_ips` so router multicast NAT
/// (e.g. rewriting UDP source to `192.168.1.1`) cannot overwrite the peer's reachable address.
pub fn resolve_peer_ip(
    packet_src: IpAddr,
    advertised_ips: &[String],
    local_ifaces: &[(Ipv4Addr, Ipv4Addr)],
) -> IpAddr {
    let valid: Vec<Ipv4Addr> = advertised_ips
        .iter()
        .filter_map(|s| s.parse::<Ipv4Addr>().ok())
        .filter(|ip| {
            !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && !ip.is_broadcast()
        })
        .collect();

    if valid.is_empty() {
        return packet_src;
    }

    if let IpAddr::V4(src_v4) = packet_src {
        if valid.contains(&src_v4) {
            return packet_src;
        }
    }

    for &candidate in &valid {
        if local_ifaces
            .iter()
            .any(|&(local_ip, bcast)| same_subnet(candidate, local_ip, bcast))
        {
            return IpAddr::V4(candidate);
        }
    }

    IpAddr::V4(valid[0])
}

fn bind_udp_discovery_socket(port: u16) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_broadcast(true)?;
    socket.set_nonblocking(true)?;
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    socket.bind(&addr.into())?;

    // Best-effort multicast join on every real IPv4 NIC (for routers/Wi-Fi where broadcast is filtered)
    let _ = socket.set_multicast_loop_v4(false);
    let ifaces = list_local_ipv4_interfaces();
    if ifaces.is_empty() {
        let _ = socket.join_multicast_v4(&MULTICAST_GROUP, &Ipv4Addr::UNSPECIFIED);
    } else {
        for (ip, _) in &ifaces {
            let _ = socket.join_multicast_v4(&MULTICAST_GROUP, ip);
        }
    }

    let std_sock: std::net::UdpSocket = socket.into();
    UdpSocket::from_std(std_sock)
}

async fn send_discovery_burst(
    sock: &UdpSocket,
    packet: &[u8],
    udp_port: u16,
    recent_peers: &RecentPeersStore,
) {
    let mut targets: Vec<Ipv4Addr> = Vec::new();
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();

    // 1. Directed subnet broadcast on every real IPv4 NIC
    for (_, bcast) in list_local_ipv4_interfaces() {
        if seen.insert(bcast) {
            targets.push(bcast);
        }
    }
    // 2. Global limited broadcast
    if seen.insert(Ipv4Addr::BROADCAST) {
        targets.push(Ipv4Addr::BROADCAST);
    }
    // 3. Dedicated multicast group
    if seen.insert(MULTICAST_GROUP) {
        targets.push(MULTICAST_GROUP);
    }
    // 4. Unicast to previously discovered/connected peers (survives broadcast/multicast isolation)
    for ip in recent_peers.list_ipv4() {
        if seen.insert(ip) {
            targets.push(ip);
        }
    }

    for ip in targets {
        let _ = sock.send_to(packet, SocketAddr::from((ip, udp_port))).await;
    }
}

/// Spawns Stealth UDP Discovery broadcaster + listener + staleness monitor.
#[allow(clippy::too_many_arguments)]
pub fn spawn_discovery(
    udp_port: u16,
    tcp_port: u16,
    device_name: String,
    identity: DeviceIdentity,
    psk: Arc<RwLock<[u8; 32]>>,
    registry: PeerRegistry,
    recent_peers: RecentPeersStore,
    rescan_notify: Arc<Notify>,
    on_peers_updated: Arc<dyn Fn(Vec<PeerInfo>) + Send + Sync>,
    on_packet_dropped: Arc<dyn Fn(IpAddr) + Send + Sync>,
    mut shutdown: watch::Receiver<bool>,
) -> std::io::Result<()> {
    let socket = Arc::new(bind_udp_discovery_socket(udp_port)?);
    let own_device_id = identity.device_id();
    let own_pubkey_hex = identity.public_key_hex();

    // Task 1: Periodic signed multi-NIC broadcast + multicast + recent-peer unicast
    {
        let sock = socket.clone();
        let psk_ref = psk.clone();
        let dev_id = own_device_id.clone();
        let dev_name = device_name.clone();
        let pubkey_hex = own_pubkey_hex.clone();
        let recent = recent_peers.clone();
        let mut rx_shutdown = shutdown.clone();

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(BEACON_INTERVAL_SECS));
            loop {
                let should_send = tokio::select! {
                    _ = rx_shutdown.changed() => {
                        if *rx_shutdown.borrow() { break; }
                        false
                    }
                    _ = ticker.tick() => true,
                    _ = rescan_notify.notified() => true,
                };
                if should_send {
                    let secret = hex::encode(*psk_ref.read().unwrap());
                    let beacon = DiscoveryBeacon {
                        device_id: dev_id.clone(),
                        device_name: dev_name.clone(),
                        identity_pubkey_hex: pubkey_hex.clone(),
                        tcp_port,
                        timestamp: now_unix(),
                        advertised_ips: list_local_lan_ips(),
                    };
                    if let Ok(packet) = sign_beacon(&beacon, &secret) {
                        send_discovery_burst(&sock, &packet, udp_port, &recent).await;
                    }
                }
            }
        });
    }

    // Task 2: UDP receiver with silent drop on invalid HMAC / stale timestamp
    {
        let sock = socket.clone();
        let reg = registry.clone();
        let psk_ref = psk;
        let recent = recent_peers;
        let cb = on_peers_updated.clone();
        let on_drop = on_packet_dropped;
        let mut rx_shutdown = shutdown.clone();

        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                tokio::select! {
                    _ = rx_shutdown.changed() => {
                        if *rx_shutdown.borrow() { break; }
                    }
                    res = sock.recv_from(&mut buf) => {
                        if let Ok((len, addr)) = res {
                            let now = now_unix();
                            let secret = hex::encode(*psk_ref.read().unwrap());
                            if let Some(beacon) = verify_beacon(&buf[..len], &secret, now) {
                                if beacon.device_id != own_device_id {
                                    let resolved_ip = resolve_peer_ip(
                                        addr.ip(),
                                        &beacon.advertised_ips,
                                        &list_local_ipv4_interfaces(),
                                    );
                                    recent.record(resolved_ip);
                                    reg.upsert(beacon, resolved_ip, now);
                                    cb(reg.refresh_trust_and_liveness(now));
                                }
                            } else {
                                // Invalid signature or stale timestamp => silent drop + Security Shield telemetry.
                                on_drop(addr.ip());
                            }
                        }
                    }
                }
            }
        });
    }

    // Task 3: Staleness reaper (marks offline if unseen > 8s)
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() { break; }
                }
                _ = ticker.tick() => {
                    let list = registry.refresh_trust_and_liveness(now_unix());
                    on_peers_updated(list);
                }
            }
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use tempfile::tempdir;

    #[test]
    fn auto_trust_psk_peers_marks_discovered_peer_trusted() {
        let dir = tempdir().unwrap();
        let store = TrustedPeerStore::load(&dir.path().join("trusted_peers.json"));
        let registry = PeerRegistry::new(store, Arc::new(AtomicBool::new(true)));

        let beacon = DiscoveryBeacon {
            device_id: "abcdef0123456789".to_string(),
            device_name: "PC-Home".to_string(),
            identity_pubkey_hex: "11".repeat(32),
            tcp_port: 47822,
            timestamp: 1_800_000_000,
            advertised_ips: vec!["192.168.1.20".to_string()],
        };
        registry.upsert(beacon, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 1_800_000_000);

        let peer = registry.get("abcdef0123456789").unwrap();
        assert!(peer.is_trusted);
        assert!(peer.online);

        let refreshed = registry.refresh_trust_and_liveness(1_800_000_002);
        assert_eq!(refreshed.len(), 1);
        assert!(refreshed[0].is_trusted);
    }

    #[test]
    fn list_local_ipv4_interfaces_filters_loopback_and_link_local() {
        let ifaces = list_local_ipv4_interfaces();
        for (ip, bcast) in &ifaces {
            assert!(!ip.is_loopback(), "loopback must be excluded");
            assert!(!ip.is_link_local(), "link-local 169.254.x.x must be excluded");
            assert!(!ip.is_unspecified(), "0.0.0.0 must be excluded");
            assert!(!bcast.is_unspecified(), "broadcast IP must be valid");
        }
        let lan_ips = list_local_lan_ips();
        assert_eq!(lan_ips.len(), ifaces.len());
    }

    #[test]
    fn recent_peers_store_persists_deduplicates_and_caps_at_16() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("recent_peers.json");
        let store = RecentPeersStore::load(&path);

        // Loopback and link-local are ignored
        store.record(IpAddr::V4(Ipv4Addr::LOCALHOST));
        store.record(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 10)));
        assert!(store.list_ipv4().is_empty());

        for i in 1..=20u8 {
            store.record(IpAddr::V4(Ipv4Addr::new(192, 168, 1, i)));
        }
        // Re-recording an older IP moves it to the front without duplicating
        store.record(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)));

        let reloaded = RecentPeersStore::load(&path);
        let list = reloaded.list_ipv4();
        assert_eq!(list.len(), 16);
        assert_eq!(list[0], Ipv4Addr::new(192, 168, 1, 10));
        assert_eq!(list[1], Ipv4Addr::new(192, 168, 1, 20));
    }

    #[test]
    fn resolve_peer_ip_ignores_router_multicast_nat() {
        let local = vec![(Ipv4Addr::new(192, 168, 1, 34), Ipv4Addr::new(192, 168, 1, 255))];
        let advertised = vec!["192.168.1.205".to_string()];
        let resolved = resolve_peer_ip(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            &advertised,
            &local,
        );
        assert_eq!(resolved, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 205)));
    }

    #[test]
    fn resolve_peer_ip_keeps_direct_packet_src_when_advertised() {
        let local = vec![(Ipv4Addr::new(192, 168, 1, 34), Ipv4Addr::new(192, 168, 1, 255))];
        let advertised = vec!["10.0.0.5".to_string(), "192.168.1.205".to_string()];
        let resolved = resolve_peer_ip(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 205)),
            &advertised,
            &local,
        );
        assert_eq!(resolved, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 205)));
    }

    #[test]
    fn resolve_peer_ip_prefers_matching_local_subnet_on_multi_nic() {
        let local = vec![(Ipv4Addr::new(192, 168, 1, 34), Ipv4Addr::new(192, 168, 1, 255))];
        let advertised = vec![
            "172.20.10.2".to_string(),
            "192.168.1.205".to_string(),
            "10.0.0.9".to_string(),
        ];
        let resolved = resolve_peer_ip(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            &advertised,
            &local,
        );
        assert_eq!(resolved, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 205)));

        // When no local subnet matches, fall back to the first valid advertised IP
        let unrelated_local = vec![(Ipv4Addr::new(10, 8, 0, 2), Ipv4Addr::new(10, 8, 0, 255))];
        let fallback = resolve_peer_ip(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            &advertised,
            &unrelated_local,
        );
        assert_eq!(fallback, IpAddr::V4(Ipv4Addr::new(172, 20, 10, 2)));
    }

    #[test]
    fn resolve_peer_ip_falls_back_to_packet_src_when_advertised_empty_or_invalid() {
        let local = vec![(Ipv4Addr::new(192, 168, 1, 34), Ipv4Addr::new(192, 168, 1, 255))];
        let src = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 205));
        assert_eq!(resolve_peer_ip(src, &[], &local), src);
        let invalid = vec![
            "127.0.0.1".to_string(),
            "169.254.1.5".to_string(),
            "not-an-ip".to_string(),
        ];
        assert_eq!(resolve_peer_ip(src, &invalid, &local), src);
    }
}
