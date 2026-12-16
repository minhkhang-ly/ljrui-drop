pub mod discovery;
pub mod engine;
pub mod pairing;
pub mod protocol;
pub mod sanitize;

use thiserror::Error;

pub const DEFAULT_DISCOVERY_PORT: u16 = 47821;
pub const DEFAULT_TRANSFER_PORT: u16 = 47822;

#[derive(Debug, Error)]
pub enum TransferError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("crypto error: {0}")]
    Crypto(#[from] core_crypto::session::SessionError),
    #[error("invalid path (blocked for security): {0}")]
    InvalidPath(String),
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("peer not found: {0}")]
    PeerNotFound(String),
    #[error("pairing failed: {0}")]
    PairingFailed(String),
    #[error("transfer rejected: {0}")]
    Rejected(String),
    #[error("transfer cancelled")]
    Cancelled,
    #[error("chunk integrity mismatch (BLAKE3 failed) on file {file_index} chunk {chunk_index}")]
    HashMismatch { file_index: u32, chunk_index: u32 },
}
