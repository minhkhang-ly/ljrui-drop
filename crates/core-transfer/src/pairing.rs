use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const PIN_TTL_SECS: u64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub device_id: String,
    pub device_name: String,
    pub identity_pubkey_hex: String,
    pub paired_at: u64,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub custom_download_dir: Option<String>,
    #[serde(default)]
    pub auto_accept_override: Option<bool>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct PendingPairing {
    pub pin: String,
    pub peer_name: String,
    pub identity_pubkey_hex: String,
    pub created_at: Instant,
}

#[derive(Clone)]
pub struct TrustedPeerStore {
    path: PathBuf,
    peers: Arc<RwLock<HashMap<String, TrustedPeer>>>,
    pending_pins: Arc<RwLock<HashMap<String, PendingPairing>>>,
}

impl TrustedPeerStore {
    pub fn load(path: &Path) -> Self {
        let initial: HashMap<String, TrustedPeer> = if path.exists() {
            fs::read_to_string(path)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<TrustedPeer>>(&s).ok())
                .map(|list| list.into_iter().map(|p| (p.device_id.clone(), p)).collect())
                .unwrap_or_default()
        } else {
            HashMap::new()
        };

        Self {
            path: path.to_path_buf(),
            peers: Arc::new(RwLock::new(initial)),
            pending_pins: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn is_trusted(&self, device_id: &str, pubkey_hex: &str) -> bool {
        let guard = self.peers.read().unwrap();
        guard
            .get(device_id)
            .map(|p| p.identity_pubkey_hex.eq_ignore_ascii_case(pubkey_hex))
            .unwrap_or(false)
    }

    pub fn is_device_id_trusted(&self, device_id: &str) -> bool {
        self.peers.read().unwrap().contains_key(device_id)
    }

    pub fn list(&self) -> Vec<TrustedPeer> {
        self.peers.read().unwrap().values().cloned().collect()
    }

    pub fn get_peer(&self, device_id: &str) -> Option<TrustedPeer> {
        self.peers.read().unwrap().get(device_id).cloned()
    }

    pub fn trust_peer(&self, device_id: String, device_name: String, identity_pubkey_hex: String) {
        let paired_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        {
            let mut guard = self.peers.write().unwrap();
            let existing = guard.get(&device_id).cloned();
            let peer = TrustedPeer {
                device_id: device_id.clone(),
                device_name,
                identity_pubkey_hex,
                paired_at,
                alias: existing.as_ref().and_then(|p| p.alias.clone()),
                custom_download_dir: existing.as_ref().and_then(|p| p.custom_download_dir.clone()),
                auto_accept_override: existing.as_ref().and_then(|p| p.auto_accept_override),
                pinned: existing.map(|p| p.pinned).unwrap_or(false),
            };
            guard.insert(device_id, peer);
        }
        self.persist();
    }

    pub fn update_peer_rules(
        &self,
        device_id: &str,
        alias: Option<String>,
        custom_download_dir: Option<String>,
        auto_accept_override: Option<bool>,
        pinned: bool,
    ) -> Result<TrustedPeer, String> {
        let updated = {
            let mut guard = self.peers.write().unwrap();
            let Some(peer) = guard.get_mut(device_id) else {
                return Err("Thiết bị chưa nằm trong danh sách tin cậy".to_string());
            };
            peer.alias = alias.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            peer.custom_download_dir = custom_download_dir
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            peer.auto_accept_override = auto_accept_override;
            peer.pinned = pinned;
            peer.clone()
        };
        self.persist();
        Ok(updated)
    }

    pub fn remove_peer(&self, device_id: &str) {
        {
            let mut guard = self.peers.write().unwrap();
            guard.remove(device_id);
        }
        self.persist();
    }

    fn persist(&self) {
        let list: Vec<TrustedPeer> = self.peers.read().unwrap().values().cloned().collect();
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&list) {
            let _ = fs::write(&self.path, json);
        }
    }

    /// Generates a 6-digit pairing PIN for an incoming pairing request.
    pub fn create_pending_pin(
        &self,
        peer_device_id: String,
        peer_name: String,
        identity_pubkey_hex: String,
    ) -> String {
        let pin_num: u32 = rand::thread_rng().gen_range(100_000..=999_999);
        let pin = format!("{:06}", pin_num);
        let mut guard = self.pending_pins.write().unwrap();
        guard.retain(|_, v| v.created_at.elapsed().as_secs() < PIN_TTL_SECS);
        guard.insert(
            peer_device_id,
            PendingPairing {
                pin: pin.clone(),
                peer_name,
                identity_pubkey_hex,
                created_at: Instant::now(),
            },
        );
        pin
    }

    /// Verifies a PIN submitted by the remote peer; if valid, trusts the peer and consumes the PIN.
    pub fn verify_pending_pin(
        &self,
        peer_device_id: &str,
        submitted_pin: &str,
        verified_pubkey_hex: &str,
    ) -> Result<PendingPairing, String> {
        let mut guard = self.pending_pins.write().unwrap();
        let Some(entry) = guard.get(peer_device_id) else {
            return Err("No active pairing request for this device".to_string());
        };
        if entry.created_at.elapsed().as_secs() >= PIN_TTL_SECS {
            guard.remove(peer_device_id);
            return Err("Pairing PIN expired".to_string());
        }
        if !entry
            .identity_pubkey_hex
            .eq_ignore_ascii_case(verified_pubkey_hex)
        {
            return Err("Peer identity public key mismatch".to_string());
        }
        if !constant_time_eq(entry.pin.as_bytes(), submitted_pin.trim().as_bytes()) {
            return Err("Incorrect 6-digit PIN".to_string());
        }

        let accepted = guard.remove(peer_device_id).unwrap();
        drop(guard);
        self.trust_peer(
            peer_device_id.to_string(),
            accepted.peer_name.clone(),
            accepted.identity_pubkey_hex.clone(),
        );
        Ok(accepted)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
