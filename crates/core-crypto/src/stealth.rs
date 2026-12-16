use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

pub const DEFAULT_CLUSTER_SECRET: &str =
    "1979e7e9b7278854193f3456c0cecb09e22ee78fa0191d7454fa8bb51d113697";
pub const MAX_CLOCK_SKEW_SECS: u64 = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub device_id: String,
    pub device_name: String,
    pub identity_pubkey_hex: String,
    pub tcp_port: u16,
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advertised_ips: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedBeacon {
    pub beacon: DiscoveryBeacon,
    pub mac_hex: String,
}

pub fn sign_beacon(beacon: &DiscoveryBeacon, cluster_secret: &str) -> Result<Vec<u8>, serde_json::Error> {
    let payload = serde_json::to_vec(beacon)?;
    let mut mac =
        HmacSha256::new_from_slice(cluster_secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(&payload);
    let mac_hex = hex::encode(mac.finalize().into_bytes());

    let signed = SignedBeacon {
        beacon: beacon.clone(),
        mac_hex,
    };
    serde_json::to_vec(&signed)
}

/// Verifies HMAC-SHA256 signature and timestamp window (<= 300s).
/// Returns `None` on any mismatch so callers silently drop invalid packets.
pub fn verify_beacon(raw: &[u8], cluster_secret: &str, now_unix: u64) -> Option<DiscoveryBeacon> {
    let signed: SignedBeacon = serde_json::from_slice(raw).ok()?;
    let drift = now_unix.abs_diff(signed.beacon.timestamp);
    if drift > MAX_CLOCK_SKEW_SECS {
        return None;
    }

    let mac_bytes = hex::decode(signed.mac_hex.trim()).ok()?;
    let payload = serde_json::to_vec(&signed.beacon).ok()?;

    let mut mac =
        HmacSha256::new_from_slice(cluster_secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(&payload);
    mac.verify_slice(&mac_bytes).ok()?;

    Some(signed.beacon)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_beacon(ts: u64) -> DiscoveryBeacon {
        DiscoveryBeacon {
            device_id: "0123456789abcdef".to_string(),
            device_name: "DESKTOP-LJRUI".to_string(),
            identity_pubkey_hex: "aa".repeat(32),
            tcp_port: 47822,
            timestamp: ts,
            advertised_ips: vec!["192.168.1.205".to_string()],
        }
    }

    #[test]
    fn valid_secret_and_fresh_timestamp_passes() {
        let beacon = sample_beacon(1_800_000_000);
        let raw = sign_beacon(&beacon, DEFAULT_CLUSTER_SECRET).unwrap();
        let verified = verify_beacon(&raw, DEFAULT_CLUSTER_SECRET, 1_800_000_180);
        assert_eq!(verified, Some(beacon));
    }

    #[test]
    fn wrong_secret_is_silently_dropped() {
        let beacon = sample_beacon(1_800_000_000);
        let raw = sign_beacon(&beacon, "wrong-secret").unwrap();
        assert_eq!(verify_beacon(&raw, DEFAULT_CLUSTER_SECRET, 1_800_000_000), None);
    }

    #[test]
    fn default_cluster_secret_matches_embedded_network_psk() {
        assert_eq!(hex::encode(crate::EMBEDDED_NETWORK_PSK), DEFAULT_CLUSTER_SECRET);
    }

    #[test]
    fn stale_timestamp_over_300s_is_silently_dropped() {
        let beacon = sample_beacon(1_800_000_000);
        let raw = sign_beacon(&beacon, DEFAULT_CLUSTER_SECRET).unwrap();
        assert!(verify_beacon(&raw, DEFAULT_CLUSTER_SECRET, 1_800_000_300).is_some());
        assert_eq!(verify_beacon(&raw, DEFAULT_CLUSTER_SECRET, 1_800_000_301), None);
        assert_eq!(verify_beacon(&raw, DEFAULT_CLUSTER_SECRET, 1_799_999_699), None);
    }

    #[test]
    fn tampered_advertised_ips_is_silently_dropped() {
        let beacon = sample_beacon(1_800_000_000);
        let raw = sign_beacon(&beacon, DEFAULT_CLUSTER_SECRET).unwrap();
        let tampered = String::from_utf8(raw)
            .unwrap()
            .replace("192.168.1.205", "192.168.1.1");
        assert_eq!(
            verify_beacon(tampered.as_bytes(), DEFAULT_CLUSTER_SECRET, 1_800_000_000),
            None
        );
    }
}
