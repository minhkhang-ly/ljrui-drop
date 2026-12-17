use crate::TransferError;
use core_crypto::session::{
    initiate_handshake_with_psk, respond_handshake_with_psk, HandshakeMessage, SessionCipher,
};
use core_crypto::DeviceIdentity;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Extensions already compressed at the format level — bypassing LZ4 avoids wasted CPU
/// cycles and improves throughput on gigabit/multi-gigabit LAN links.
const PRECOMPRESSED_EXTENSIONS: &[&str] = &[
    // Archives & installers
    "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "cab", "iso", "dmg", "msi",
    "apk", "ipa", "jar", "whl",
    // Video
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "flv", "wmv", "ts", "mts", "m2ts",
    // Audio
    "mp3", "aac", "m4a", "ogg", "opus", "flac", "wma",
    // Images
    "jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "avif",
    // Compressed office/document containers
    "pdf", "docx", "xlsx", "pptx",
];

pub fn should_bypass_lz4(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            PRECOMPRESSED_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

pub const CHUNK_SIZE: usize = 4 * 1024 * 1024; // 4 MB
pub const DELTA_SYNC_THRESHOLD: u64 = 32 * 1024 * 1024; // 32 MB
pub const SMALL_FILE_PRIORITY_BYTES: u64 = 8 * 1024 * 1024; // 8 MB
pub const PARALLEL_THRESHOLD: u64 = 16 * 1024 * 1024; // 16 MB
pub const MAX_PARALLEL_STREAMS: usize = 8;
pub const DEFAULT_PARALLEL_STREAMS: u8 = 4;
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024; // 8 MB safety limit
pub const MAX_CLIPBOARD_BYTES: u64 = 64 * 1024 * 1024; // 64 MB cap

const FRAME_CONTROL: u8 = 0x01;
const FRAME_CHUNK: u8 = 0x02;
const FRAME_BENCHMARK: u8 = 0x03;
const CHUNK_FLAG_LZ4: u8 = 0x01;
const CHUNK_HEADER_LEN: usize = 4 + 4 + 4 + 1 + 32; // 45 bytes

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileOffer {
    pub relative_path: String,
    pub size: u64,
    pub total_chunks: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeltaBlockHash {
    pub block_index: u32,
    pub blake3_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WireMessage {
    PairRequest {
        device_id: String,
        device_name: String,
        identity_pubkey_hex: String,
    },
    PairChallenge {
        peer_device_id: String,
        peer_name: String,
    },
    PairVerify {
        device_id: String,
        device_name: String,
        identity_pubkey_hex: String,
        pin: String,
    },
    PairResult {
        accepted: bool,
        peer_device_id: String,
        peer_name: String,
        identity_pubkey_hex: String,
        message: String,
    },
    TransferOffer {
        transfer_id: String,
        sender_device_id: String,
        sender_name: String,
        files: Vec<FileOffer>,
        chunk_size: u32,
        is_clipboard: bool,
        clipboard_mime: Option<String>,
        parallel_streams: u8,
        #[serde(default)]
        is_app_update: bool,
        #[serde(default)]
        update_version: Option<String>,
        #[serde(default)]
        update_sha256: Option<String>,
        #[serde(default)]
        sync_pair_id: Option<String>,
        #[serde(default)]
        sync_base_hash: Option<String>,
        #[serde(default)]
        delta_reuse_chunks: Vec<u32>,
    },
    DeltaManifestRequest {
        pair_id: String,
        sender_device_id: String,
        relative_path: String,
        file_size: u64,
        block_size: u32,
    },
    DeltaManifestResponse {
        exists: bool,
        file_size: u64,
        blocks: Vec<DeltaBlockHash>,
    },
    TransferAccept {
        transfer_id: String,
        session_token: String,
        completed_chunks: Vec<Vec<u32>>,
        #[serde(default)]
        skipped_file_indices: Vec<u32>,
    },
    TransferReject {
        transfer_id: String,
        reason: String,
    },
    StreamAttach {
        transfer_id: String,
        session_token: String,
    },
    StreamAttached {
        ok: bool,
        message: Option<String>,
    },
    ChunkAck {
        file_index: u32,
        chunk_index: u32,
    },
    TransferComplete {
        transfer_id: String,
        ok: bool,
        error: Option<String>,
    },
    TransferCancel {
        transfer_id: String,
    },
    Ping {
        device_id: String,
        device_name: String,
        tcp_port: u16,
    },
    Pong {
        device_id: String,
        device_name: String,
        tcp_port: u16,
    },
    QuickText {
        transfer_id: String,
        sender_device_id: String,
        sender_name: String,
        text: String,
        timestamp: u64,
    },
    QuickTextAck {
        transfer_id: String,
    },
    SyncDelete {
        pair_id: String,
        sender_device_id: String,
        relative_path: String,
    },
    SyncDeleteAck {
        pair_id: String,
        ok: bool,
    },
    BenchmarkPing {
        nonce: u64,
    },
    BenchmarkPong {
        nonce: u64,
    },
    BenchmarkSink {
        total_bytes: u64,
    },
    BenchmarkAck {
        received_bytes: u64,
        elapsed_ms: u64,
    },
}

#[derive(Debug, Clone)]
pub struct ChunkFrame {
    pub file_index: u32,
    pub chunk_index: u32,
    pub raw_len: u32,
    pub compressed: bool,
    pub blake3_hash: [u8; 32],
    pub payload: Vec<u8>,
}

impl ChunkFrame {
    /// Builds a chunk frame, applying LZ4 compression only when it saves at least 10%.
    pub fn from_raw(file_index: u32, chunk_index: u32, raw: Vec<u8>) -> Self {
        Self::from_raw_with_hint(file_index, chunk_index, raw, false)
    }

    /// Builds a chunk frame; when `bypass_lz4` is true (already-compressed media/archives),
    /// skips LZ4 compression completely to maximize LAN throughput.
    pub fn from_raw_with_hint(
        file_index: u32,
        chunk_index: u32,
        raw: Vec<u8>,
        bypass_lz4: bool,
    ) -> Self {
        let blake3_hash = core_crypto::blake3_hash(&raw);
        let raw_len = raw.len() as u32;

        if !bypass_lz4 && raw.len() >= 1024 {
            let compressed_buf = lz4_flex::compress_prepend_size(&raw);
            if compressed_buf.len() * 10 < raw.len() * 9 {
                return Self {
                    file_index,
                    chunk_index,
                    raw_len,
                    compressed: true,
                    blake3_hash,
                    payload: compressed_buf,
                };
            }
        }

        Self {
            file_index,
            chunk_index,
            raw_len,
            compressed: false,
            blake3_hash,
            payload: raw,
        }
    }

    /// Decompresses if needed and verifies BLAKE3 integrity.
    pub fn into_verified_raw(self) -> Result<Vec<u8>, TransferError> {
        let raw = if self.compressed {
            lz4_flex::decompress_size_prepended(&self.payload).map_err(|e| {
                TransferError::Protocol(format!("LZ4 decompression failed: {}", e))
            })?
        } else {
            self.payload
        };

        if raw.len() != self.raw_len as usize {
            return Err(TransferError::Protocol(format!(
                "chunk length mismatch: expected {}, got {}",
                self.raw_len,
                raw.len()
            )));
        }

        let actual_hash = core_crypto::blake3_hash(&raw);
        if actual_hash != self.blake3_hash {
            return Err(TransferError::HashMismatch {
                file_index: self.file_index,
                chunk_index: self.chunk_index,
            });
        }

        Ok(raw)
    }

    fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(1 + CHUNK_HEADER_LEN + self.payload.len());
        buf.push(FRAME_CHUNK);
        buf.extend_from_slice(&self.file_index.to_be_bytes());
        buf.extend_from_slice(&self.chunk_index.to_be_bytes());
        buf.extend_from_slice(&self.raw_len.to_be_bytes());
        buf.push(if self.compressed { CHUNK_FLAG_LZ4 } else { 0 });
        buf.extend_from_slice(&self.blake3_hash);
        buf.extend_from_slice(&self.payload);
        buf
    }

    fn decode(body: &[u8]) -> Result<Self, TransferError> {
        if body.len() < CHUNK_HEADER_LEN {
            return Err(TransferError::Protocol("truncated chunk header".to_string()));
        }
        let file_index = u32::from_be_bytes(body[0..4].try_into().unwrap());
        let chunk_index = u32::from_be_bytes(body[4..8].try_into().unwrap());
        let raw_len = u32::from_be_bytes(body[8..12].try_into().unwrap());
        let flags = body[12];
        let mut blake3_hash = [0u8; 32];
        blake3_hash.copy_from_slice(&body[13..45]);
        let payload = body[45..].to_vec();

        Ok(Self {
            file_index,
            chunk_index,
            raw_len,
            compressed: (flags & CHUNK_FLAG_LZ4) != 0,
            blake3_hash,
            payload,
        })
    }
}

#[derive(Debug)]
pub enum Frame {
    Control(WireMessage),
    Chunk(ChunkFrame),
    Benchmark(usize),
}

async fn write_raw_frame(stream: &mut TcpStream, data: &[u8]) -> Result<(), TransferError> {
    if data.len() > MAX_FRAME_BYTES {
        return Err(TransferError::Protocol("outbound frame exceeds max limit".to_string()));
    }
    let len = data.len() as u32;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(data).await?;
    Ok(())
}

async fn read_raw_frame(stream: &mut TcpStream) -> Result<Vec<u8>, TransferError> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(TransferError::Protocol(format!("invalid frame length: {}", len)));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await?;
    Ok(buf)
}

pub struct EncryptedStream {
    stream: TcpStream,
    cipher: SessionCipher,
    pub peer_pubkey: [u8; 32],
}

impl EncryptedStream {
    pub async fn connect_and_handshake(
        mut stream: TcpStream,
        identity: &DeviceIdentity,
        psk: &[u8; 32],
    ) -> Result<Self, TransferError> {
        let _ = stream.set_nodelay(true);
        let (pending, init_msg) = initiate_handshake_with_psk(identity, psk);
        let init_bytes = serde_json::to_vec(&init_msg)?;
        write_raw_frame(&mut stream, &init_bytes).await?;

        let resp_bytes = read_raw_frame(&mut stream).await?;
        let resp_msg: HandshakeMessage = serde_json::from_slice(&resp_bytes)?;
        let (cipher, peer_pubkey) = pending.finish(&resp_msg)?;

        Ok(Self {
            stream,
            cipher,
            peer_pubkey,
        })
    }

    pub async fn accept_and_handshake(
        mut stream: TcpStream,
        identity: &DeviceIdentity,
        psk: &[u8; 32],
    ) -> Result<Self, TransferError> {
        let _ = stream.set_nodelay(true);
        let init_bytes = read_raw_frame(&mut stream).await?;
        let init_msg: HandshakeMessage = serde_json::from_slice(&init_bytes)?;
        let (resp_msg, cipher, peer_pubkey) = respond_handshake_with_psk(identity, &init_msg, psk)?;

        let resp_bytes = serde_json::to_vec(&resp_msg)?;
        write_raw_frame(&mut stream, &resp_bytes).await?;

        Ok(Self {
            stream,
            cipher,
            peer_pubkey,
        })
    }

    pub fn peer_device_id(&self) -> String {
        core_crypto::device_id_from_pubkey(&self.peer_pubkey)
    }

    pub async fn send_control(&mut self, msg: &WireMessage) -> Result<(), TransferError> {
        let json = serde_json::to_vec(msg)?;
        let mut plain = Vec::with_capacity(1 + json.len());
        plain.push(FRAME_CONTROL);
        plain.extend_from_slice(&json);
        let ct = self.cipher.encrypt(&plain)?;
        write_raw_frame(&mut self.stream, &ct).await
    }

    pub async fn send_chunk(&mut self, chunk: &ChunkFrame) -> Result<(), TransferError> {
        let plain = chunk.encode();
        let ct = self.cipher.encrypt(&plain)?;
        write_raw_frame(&mut self.stream, &ct).await
    }

    pub async fn send_benchmark_data(&mut self, data: &[u8]) -> Result<(), TransferError> {
        let mut plain = Vec::with_capacity(1 + data.len());
        plain.push(FRAME_BENCHMARK);
        plain.extend_from_slice(data);
        let ct = self.cipher.encrypt(&plain)?;
        write_raw_frame(&mut self.stream, &ct).await
    }

    pub async fn recv_frame(&mut self) -> Result<Frame, TransferError> {
        let ct = read_raw_frame(&mut self.stream).await?;
        let plain = self.cipher.decrypt(&ct)?;
        if plain.is_empty() {
            return Err(TransferError::Protocol("empty encrypted frame".to_string()));
        }
        match plain[0] {
            FRAME_CONTROL => {
                let msg: WireMessage = serde_json::from_slice(&plain[1..])?;
                Ok(Frame::Control(msg))
            }
            FRAME_CHUNK => {
                let chunk = ChunkFrame::decode(&plain[1..])?;
                Ok(Frame::Chunk(chunk))
            }
            FRAME_BENCHMARK => Ok(Frame::Benchmark(plain.len() - 1)),
            tag => Err(TransferError::Protocol(format!("unknown frame tag: {}", tag))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_bypass_lz4_detects_compressed_extensions_and_skips_compression() {
        for name in ["movie.mp4", "CLIP.MKV", "archive.zip", "photo.JPG", "doc.pdf", "img.webp"] {
            assert!(
                should_bypass_lz4(Path::new(name)),
                "{} should bypass LZ4",
                name
            );
        }
        for name in ["notes.txt", "data.json", "server.log", "raw.bmp", "sheet.csv", "noext"] {
            assert!(
                !should_bypass_lz4(Path::new(name)),
                "{} should allow LZ4",
                name
            );
        }

        // Highly compressible data still bypasses LZ4 when hint is true, and compresses when false.
        let synthetic = vec![b'A'; 64 * 1024];
        let bypassed = ChunkFrame::from_raw_with_hint(0, 0, synthetic.clone(), true);
        assert!(!bypassed.compressed);
        assert_eq!(bypassed.payload.len(), synthetic.len());
        assert_eq!(bypassed.into_verified_raw().unwrap(), synthetic);

        let compressed = ChunkFrame::from_raw_with_hint(0, 0, synthetic.clone(), false);
        assert!(compressed.compressed);
        assert!(compressed.payload.len() < synthetic.len() / 2);
        assert_eq!(compressed.into_verified_raw().unwrap(), synthetic);
    }
}
