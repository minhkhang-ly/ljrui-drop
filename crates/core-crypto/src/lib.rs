pub mod license;
pub mod session;
pub mod stealth;

use ed25519_dalek::{SigningKey, VerifyingKey};
use rand::rngs::OsRng;
use std::fs;
use std::path::Path;
use thiserror::Error;

/// Master Ed25519 public key used to verify offline hardware-bound license files.
/// Updated automatically via `cargo run -p keygen-cli -- init-keys`.
pub const EMBEDDED_PUBLIC_KEY: [u8; 32] = [89, 79, 232, 203, 110, 102, 182, 168, 40, 231, 49, 214, 231, 89, 148, 179, 44, 163, 176, 238, 49, 37, 184, 173, 200, 137, 108, 18, 246, 179, 236, 253];

/// 256-bit Pre-Shared Build Key embedded at compile time (backup in private-keys/network.key).
/// Binds both Stealth UDP Discovery and TCP E2EE handshakes to this private portable build.
pub const EMBEDDED_NETWORK_PSK: [u8; 32] = [
    25, 121, 231, 233, 183, 39, 136, 84, 25, 63, 52, 86, 192, 206, 203, 9, 226, 46, 231, 143, 160,
    25, 29, 116, 84, 250, 139, 181, 29, 17, 54, 151,
];

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("failed to read or write identity key: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid identity key bytes")]
    InvalidKey,
}

/// Persistent Ed25519 device identity used for TOFU pairing and MITM-resistant handshakes.
#[derive(Clone)]
pub struct DeviceIdentity {
    signing_key: SigningKey,
}

impl DeviceIdentity {
    pub fn generate() -> Self {
        Self {
            signing_key: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn from_bytes(secret: [u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(&secret),
        }
    }

    pub fn load_or_create(path: &Path) -> Result<Self, IdentityError> {
        if path.exists() {
            let raw = fs::read_to_string(path)?;
            let decoded = hex::decode(raw.trim()).map_err(|_| IdentityError::InvalidKey)?;
            let arr: [u8; 32] = decoded
                .try_into()
                .map_err(|_| IdentityError::InvalidKey)?;
            return Ok(Self::from_bytes(arr));
        }
        let identity = Self::generate();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, hex::encode(identity.signing_key.to_bytes()))?;
        Ok(identity)
    }

    pub fn signing_key(&self) -> &SigningKey {
        &self.signing_key
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.public_key_bytes())
    }

    /// Short deterministic device ID derived from the Ed25519 public key (16 hex chars).
    pub fn device_id(&self) -> String {
        device_id_from_pubkey(&self.public_key_bytes())
    }
}

pub fn device_id_from_pubkey(pubkey: &[u8; 32]) -> String {
    let hash = blake3::hash(pubkey);
    hex::encode(&hash.as_bytes()[..8])
}

pub fn blake3_hash(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

/// Non-secret 12-character uppercase fingerprint derived via BLAKE3 (never exposes the raw PSK).
pub fn network_psk_fingerprint(psk: &[u8; 32]) -> String {
    let hash = blake3::derive_key("ljruidrop-v1-network-psk-fingerprint", psk);
    hex::encode(&hash[..6]).to_uppercase()
}

/// Computes lowercase hex SHA-256 digest for an in-memory byte slice.
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

/// Streams a file from disk in 64 KB chunks and returns its lowercase hex SHA-256 digest.
pub fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
