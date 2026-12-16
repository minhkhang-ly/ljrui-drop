use crate::{DeviceIdentity, EMBEDDED_NETWORK_PSK};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use ed25519_dalek::{Signature, Signer, Verifier, VerifyingKey};
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;
use x25519_dalek::{EphemeralSecret, PublicKey as X25519PublicKey};

type HmacSha256 = Hmac<Sha256>;

const HANDSHAKE_DOMAIN: &[u8] = b"ljruidrop-x25519-ed25519-psk-handshake-v2";
const PSK_MAC_DOMAIN: &[u8] = b"ljruidrop-psk-handshake-mac-v2";
const KDF_CONTEXT_I2R: &str = "ljruidrop-v2-psk-aes256gcm-initiator-to-responder";
const KDF_CONTEXT_R2I: &str = "ljruidrop-v2-psk-aes256gcm-responder-to-initiator";
const KDF_CONTEXT_REKEY: &str = "ljruidrop-v2-session-rekey-1gb";

/// Automatic directional key ratchet interval (1 GiB of plaintext per direction).
pub const REKEY_BYTES_THRESHOLD: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("pre-shared network key authentication failed")]
    InvalidPskAuth,
    #[error("invalid peer Ed25519 public key")]
    InvalidPeerKey,
    #[error("peer handshake signature verification failed")]
    InvalidHandshakeSignature,
    #[error("encryption failed")]
    EncryptFailed,
    #[error("decryption failed (authentication tag mismatch)")]
    DecryptFailed,
    #[error("nonce counter exhausted")]
    NonceExhausted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeMessage {
    pub identity_pubkey: [u8; 32],
    pub ephemeral_pubkey: [u8; 32],
    pub nonce: [u8; 16],
    pub signature_hex: String,
    pub psk_mac_hex: String,
}

pub struct PendingInitiatorHandshake {
    ephemeral_secret: EphemeralSecret,
    ephemeral_pubkey: [u8; 32],
    nonce: [u8; 16],
    identity_pubkey: [u8; 32],
    psk: [u8; 32],
}

fn handshake_transcript(
    role: u8,
    own_ephemeral: &[u8; 32],
    own_nonce: &[u8; 16],
    peer_ephemeral: Option<&[u8; 32]>,
    peer_nonce: Option<&[u8; 16]>,
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(HANDSHAKE_DOMAIN.len() + 1 + 32 + 16 + 32 + 16);
    buf.extend_from_slice(HANDSHAKE_DOMAIN);
    buf.push(role);
    buf.extend_from_slice(own_ephemeral);
    buf.extend_from_slice(own_nonce);
    if let Some(pe) = peer_ephemeral {
        buf.extend_from_slice(pe);
    }
    if let Some(pn) = peer_nonce {
        buf.extend_from_slice(pn);
    }
    buf
}

fn compute_psk_mac(psk: &[u8; 32], identity_pubkey: &[u8; 32], transcript: &[u8]) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(psk).expect("HMAC accepts any key size");
    mac.update(PSK_MAC_DOMAIN);
    mac.update(identity_pubkey);
    mac.update(transcript);
    hex::encode(mac.finalize().into_bytes())
}

fn verify_psk_mac(
    psk: &[u8; 32],
    identity_pubkey: &[u8; 32],
    transcript: &[u8],
    psk_mac_hex: &str,
) -> Result<(), SessionError> {
    let mac_bytes = hex::decode(psk_mac_hex.trim()).map_err(|_| SessionError::InvalidPskAuth)?;
    let mut mac = <HmacSha256 as Mac>::new_from_slice(psk).expect("HMAC accepts any key size");
    mac.update(PSK_MAC_DOMAIN);
    mac.update(identity_pubkey);
    mac.update(transcript);
    mac.verify_slice(&mac_bytes)
        .map_err(|_| SessionError::InvalidPskAuth)
}

fn verify_sig(
    pubkey: &[u8; 32],
    transcript: &[u8],
    signature_hex: &str,
) -> Result<(), SessionError> {
    let vk = VerifyingKey::from_bytes(pubkey).map_err(|_| SessionError::InvalidPeerKey)?;
    let sig_bytes = hex::decode(signature_hex).map_err(|_| SessionError::InvalidHandshakeSignature)?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| SessionError::InvalidHandshakeSignature)?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(transcript, &sig)
        .map_err(|_| SessionError::InvalidHandshakeSignature)
}

fn derive_session_keys(
    psk: &[u8; 32],
    shared_secret: &[u8; 32],
    init_nonce: &[u8; 16],
    resp_nonce: &[u8; 16],
    init_id: &[u8; 32],
    resp_id: &[u8; 32],
) -> ([u8; 32], [u8; 32]) {
    let mut material = Vec::with_capacity(32 + 32 + 16 + 16 + 32 + 32);
    material.extend_from_slice(psk);
    material.extend_from_slice(shared_secret);
    material.extend_from_slice(init_nonce);
    material.extend_from_slice(resp_nonce);
    material.extend_from_slice(init_id);
    material.extend_from_slice(resp_id);

    let i2r = blake3::derive_key(KDF_CONTEXT_I2R, &material);
    let r2i = blake3::derive_key(KDF_CONTEXT_R2I, &material);
    (i2r, r2i)
}

/// Step 1 (Initiator): generate ephemeral X25519 key + Ed25519 signature + PSK MAC using default PSK.
pub fn initiate_handshake(
    identity: &DeviceIdentity,
) -> (PendingInitiatorHandshake, HandshakeMessage) {
    initiate_handshake_with_psk(identity, &EMBEDDED_NETWORK_PSK)
}

/// Step 1 (Initiator) with explicit 256-bit PSK.
pub fn initiate_handshake_with_psk(
    identity: &DeviceIdentity,
    psk: &[u8; 32],
) -> (PendingInitiatorHandshake, HandshakeMessage) {
    let ephemeral_secret = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pubkey = X25519PublicKey::from(&ephemeral_secret).to_bytes();
    let mut nonce = [0u8; 16];
    OsRng.fill_bytes(&mut nonce);

    let identity_pubkey = identity.public_key_bytes();
    let transcript = handshake_transcript(0, &ephemeral_pubkey, &nonce, None, None);
    let sig: Signature = identity.signing_key().sign(&transcript);
    let psk_mac_hex = compute_psk_mac(psk, &identity_pubkey, &transcript);

    let msg = HandshakeMessage {
        identity_pubkey,
        ephemeral_pubkey,
        nonce,
        signature_hex: hex::encode(sig.to_bytes()),
        psk_mac_hex,
    };

    let pending = PendingInitiatorHandshake {
        ephemeral_secret,
        ephemeral_pubkey,
        nonce,
        identity_pubkey,
        psk: *psk,
    };
    (pending, msg)
}

/// Step 2 (Responder): verify initiator PSK MAC + signature, sign transcript, derive cipher using default PSK.
pub fn respond_handshake(
    identity: &DeviceIdentity,
    init_msg: &HandshakeMessage,
) -> Result<(HandshakeMessage, SessionCipher, [u8; 32]), SessionError> {
    respond_handshake_with_psk(identity, init_msg, &EMBEDDED_NETWORK_PSK)
}

/// Step 2 (Responder) with explicit 256-bit PSK.
pub fn respond_handshake_with_psk(
    identity: &DeviceIdentity,
    init_msg: &HandshakeMessage,
    psk: &[u8; 32],
) -> Result<(HandshakeMessage, SessionCipher, [u8; 32]), SessionError> {
    let init_transcript =
        handshake_transcript(0, &init_msg.ephemeral_pubkey, &init_msg.nonce, None, None);
    verify_psk_mac(
        psk,
        &init_msg.identity_pubkey,
        &init_transcript,
        &init_msg.psk_mac_hex,
    )?;
    verify_sig(
        &init_msg.identity_pubkey,
        &init_transcript,
        &init_msg.signature_hex,
    )?;

    let ephemeral_secret = EphemeralSecret::random_from_rng(OsRng);
    let ephemeral_pubkey = X25519PublicKey::from(&ephemeral_secret).to_bytes();
    let mut nonce = [0u8; 16];
    OsRng.fill_bytes(&mut nonce);

    let own_pubkey = identity.public_key_bytes();
    let resp_transcript = handshake_transcript(
        1,
        &ephemeral_pubkey,
        &nonce,
        Some(&init_msg.ephemeral_pubkey),
        Some(&init_msg.nonce),
    );
    let sig: Signature = identity.signing_key().sign(&resp_transcript);
    let psk_mac_hex = compute_psk_mac(psk, &own_pubkey, &resp_transcript);

    let shared = ephemeral_secret.diffie_hellman(&X25519PublicKey::from(init_msg.ephemeral_pubkey));
    let (i2r, r2i) = derive_session_keys(
        psk,
        shared.as_bytes(),
        &init_msg.nonce,
        &nonce,
        &init_msg.identity_pubkey,
        &own_pubkey,
    );

    let resp_msg = HandshakeMessage {
        identity_pubkey: own_pubkey,
        ephemeral_pubkey,
        nonce,
        signature_hex: hex::encode(sig.to_bytes()),
        psk_mac_hex,
    };

    // Responder sends with r2i, receives with i2r.
    let cipher = SessionCipher::new(&r2i, &i2r);
    Ok((resp_msg, cipher, init_msg.identity_pubkey))
}

impl PendingInitiatorHandshake {
    /// Step 3 (Initiator): verify responder PSK MAC + signature and derive cipher.
    pub fn finish(
        self,
        resp_msg: &HandshakeMessage,
    ) -> Result<(SessionCipher, [u8; 32]), SessionError> {
        let resp_transcript = handshake_transcript(
            1,
            &resp_msg.ephemeral_pubkey,
            &resp_msg.nonce,
            Some(&self.ephemeral_pubkey),
            Some(&self.nonce),
        );
        verify_psk_mac(
            &self.psk,
            &resp_msg.identity_pubkey,
            &resp_transcript,
            &resp_msg.psk_mac_hex,
        )?;
        verify_sig(
            &resp_msg.identity_pubkey,
            &resp_transcript,
            &resp_msg.signature_hex,
        )?;

        let shared = self
            .ephemeral_secret
            .diffie_hellman(&X25519PublicKey::from(resp_msg.ephemeral_pubkey));
        let (i2r, r2i) = derive_session_keys(
            &self.psk,
            shared.as_bytes(),
            &self.nonce,
            &resp_msg.nonce,
            &self.identity_pubkey,
            &resp_msg.identity_pubkey,
        );

        // Initiator sends with i2r, receives with r2i.
        let cipher = SessionCipher::new(&i2r, &r2i);
        Ok((cipher, resp_msg.identity_pubkey))
    }
}

/// Bidirectional AES-256-GCM cipher with strictly monotonic 64-bit counters and
/// automatic deterministic lockstep rekeying every 1 GiB of plaintext per direction.
pub struct SessionCipher {
    tx: Aes256Gcm,
    rx: Aes256Gcm,
    tx_key: [u8; 32],
    rx_key: [u8; 32],
    tx_counter: u64,
    rx_counter: u64,
    tx_bytes_since_rekey: u64,
    rx_bytes_since_rekey: u64,
    tx_rekey_count: u64,
    rx_rekey_count: u64,
    rekey_threshold: u64,
}

impl SessionCipher {
    pub fn new(tx_key: &[u8; 32], rx_key: &[u8; 32]) -> Self {
        Self::with_rekey_threshold(tx_key, rx_key, REKEY_BYTES_THRESHOLD)
    }

    pub fn with_rekey_threshold(tx_key: &[u8; 32], rx_key: &[u8; 32], rekey_threshold: u64) -> Self {
        Self {
            tx: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(tx_key)),
            rx: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(rx_key)),
            tx_key: *tx_key,
            rx_key: *rx_key,
            tx_counter: 0,
            rx_counter: 0,
            tx_bytes_since_rekey: 0,
            rx_bytes_since_rekey: 0,
            tx_rekey_count: 0,
            rx_rekey_count: 0,
            rekey_threshold: rekey_threshold.max(1),
        }
    }

    pub fn tx_rekey_count(&self) -> u64 {
        self.tx_rekey_count
    }

    pub fn rx_rekey_count(&self) -> u64 {
        self.rx_rekey_count
    }

    fn derive_next_key(current_key: &[u8; 32], next_epoch: u64) -> [u8; 32] {
        let mut material = [0u8; 40];
        material[..32].copy_from_slice(current_key);
        material[32..].copy_from_slice(&next_epoch.to_be_bytes());
        blake3::derive_key(KDF_CONTEXT_REKEY, &material)
    }

    fn nonce_from_counter(counter: u64) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        nonce[4..].copy_from_slice(&counter.to_be_bytes());
        nonce
    }

    fn maybe_rekey_tx(&mut self, plaintext_len: u64) {
        self.tx_bytes_since_rekey = self.tx_bytes_since_rekey.saturating_add(plaintext_len);
        if self.tx_bytes_since_rekey >= self.rekey_threshold {
            self.tx_rekey_count += 1;
            self.tx_key = Self::derive_next_key(&self.tx_key, self.tx_rekey_count);
            self.tx = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.tx_key));
            self.tx_counter = 0;
            self.tx_bytes_since_rekey = 0;
        }
    }

    fn maybe_rekey_rx(&mut self, plaintext_len: u64) {
        self.rx_bytes_since_rekey = self.rx_bytes_since_rekey.saturating_add(plaintext_len);
        if self.rx_bytes_since_rekey >= self.rekey_threshold {
            self.rx_rekey_count += 1;
            self.rx_key = Self::derive_next_key(&self.rx_key, self.rx_rekey_count);
            self.rx = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&self.rx_key));
            self.rx_counter = 0;
            self.rx_bytes_since_rekey = 0;
        }
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, SessionError> {
        if self.tx_counter == u64::MAX {
            return Err(SessionError::NonceExhausted);
        }
        let nonce_bytes = Self::nonce_from_counter(self.tx_counter);
        self.tx_counter += 1;
        let ct = self
            .tx
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
            .map_err(|_| SessionError::EncryptFailed)?;
        self.maybe_rekey_tx(plaintext.len() as u64);
        Ok(ct)
    }

    pub fn decrypt(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, SessionError> {
        if self.rx_counter == u64::MAX {
            return Err(SessionError::NonceExhausted);
        }
        let nonce_bytes = Self::nonce_from_counter(self.rx_counter);
        self.rx_counter += 1;
        let pt = self
            .rx
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext)
            .map_err(|_| SessionError::DecryptFailed)?;
        self.maybe_rekey_rx(pt.len() as u64);
        Ok(pt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blake3_hash;

    #[test]
    fn handshake_aes_gcm_and_blake3_chunk_roundtrip() {
        let alice = DeviceIdentity::generate();
        let bob = DeviceIdentity::generate();

        let (pending, init_msg) = initiate_handshake(&alice);
        let (resp_msg, mut bob_cipher, peer_a) = respond_handshake(&bob, &init_msg).unwrap();
        let (mut alice_cipher, peer_b) = pending.finish(&resp_msg).unwrap();

        assert_eq!(peer_a, alice.public_key_bytes());
        assert_eq!(peer_b, bob.public_key_bytes());

        let chunk = vec![0x5Au8; 64 * 1024];
        let expected_hash = blake3_hash(&chunk);

        let ct = alice_cipher.encrypt(&chunk).unwrap();
        assert_ne!(ct, chunk);
        let pt = bob_cipher.decrypt(&ct).unwrap();
        assert_eq!(pt, chunk);
        assert_eq!(blake3_hash(&pt), expected_hash);

        // Reverse direction uses independent directional key.
        let reply = b"chunk-ack-ok";
        let ct2 = bob_cipher.encrypt(reply).unwrap();
        let pt2 = alice_cipher.decrypt(&ct2).unwrap();
        assert_eq!(pt2, reply);
    }

    #[test]
    fn tampered_ciphertext_fails_decrypt() {
        let alice = DeviceIdentity::generate();
        let bob = DeviceIdentity::generate();
        let (pending, init_msg) = initiate_handshake(&alice);
        let (resp_msg, mut bob_cipher, _) = respond_handshake(&bob, &init_msg).unwrap();
        let (mut alice_cipher, _) = pending.finish(&resp_msg).unwrap();

        let mut ct = alice_cipher.encrypt(b"secret payload").unwrap();
        ct[0] ^= 0xFF;
        assert!(bob_cipher.decrypt(&ct).is_err());
    }

    #[test]
    fn matching_custom_psk_handshake_succeeds_and_wrong_psk_fails_immediately() {
        let alice = DeviceIdentity::generate();
        let bob = DeviceIdentity::generate();
        let psk_ok = [0x42u8; 32];
        let psk_wrong = [0x99u8; 32];

        // Matching custom PSK succeeds
        let (pending, init_msg) = initiate_handshake_with_psk(&alice, &psk_ok);
        let (resp_msg, mut bob_cipher, _) =
            respond_handshake_with_psk(&bob, &init_msg, &psk_ok).unwrap();
        let (mut alice_cipher, _) = pending.finish(&resp_msg).unwrap();

        let ct = alice_cipher.encrypt(b"private-lan-data").unwrap();
        assert_eq!(bob_cipher.decrypt(&ct).unwrap(), b"private-lan-data");

        // Wrong PSK on responder is rejected at handshake with InvalidPskAuth
        let (pending2, init_msg2) = initiate_handshake_with_psk(&alice, &psk_ok);
        let err = respond_handshake_with_psk(&bob, &init_msg2, &psk_wrong)
            .err()
            .expect("wrong PSK must fail handshake");
        assert!(matches!(err, SessionError::InvalidPskAuth));

        // Tampered responder PSK MAC is rejected by initiator with InvalidPskAuth
        let (mut valid_resp, _, _) =
            respond_handshake_with_psk(&bob, &init_msg2, &psk_ok).unwrap();
        valid_resp.psk_mac_hex = "00".repeat(32);
        let err2 = pending2
            .finish(&valid_resp)
            .err()
            .expect("tampered responder PSK MAC must fail");
        assert!(matches!(err2, SessionError::InvalidPskAuth));
    }

    #[test]
    fn session_rekeys_deterministically_in_lockstep_and_rotates_key_material() {
        let k_a2b = [0x11u8; 32];
        let k_b2a = [0x22u8; 32];
        // Use 1024-byte threshold in test to exercise multiple full ratchets deterministically.
        let mut alice = SessionCipher::with_rekey_threshold(&k_a2b, &k_b2a, 1024);
        let mut bob = SessionCipher::with_rekey_threshold(&k_b2a, &k_a2b, 1024);
        // Stale observer without rekeying (high threshold) to prove epoch 1 key diverges.
        let mut stale_bob = SessionCipher::with_rekey_threshold(&k_b2a, &k_a2b, u64::MAX);

        let mut ct_after_rekey = Vec::new();
        for i in 0..8u8 {
            let payload = vec![i; 600];
            let ct = alice.encrypt(&payload).unwrap();
            let pt = bob.decrypt(&ct).unwrap();
            assert_eq!(pt, payload);
            if i < 2 {
                // Before first rekey completes (2 * 600 = 1200 >= 1024 triggers after frame 1)
                let _ = stale_bob.decrypt(&ct).unwrap();
            } else if ct_after_rekey.is_empty() {
                ct_after_rekey = ct;
            }
        }

        assert_eq!(alice.tx_rekey_count(), 4);
        assert_eq!(bob.rx_rekey_count(), 4);
        // Stale cipher using epoch-0 key must fail to decrypt post-rekey frame.
        assert!(stale_bob.decrypt(&ct_after_rekey).is_err());

        // Independent reverse direction also ratchets cleanly.
        for i in 0..4u8 {
            let reply = vec![0xA0 + i; 700];
            let ct = bob.encrypt(&reply).unwrap();
            let pt = alice.decrypt(&ct).unwrap();
            assert_eq!(pt, reply);
        }
        assert_eq!(bob.tx_rekey_count(), 2);
        assert_eq!(alice.rx_rekey_count(), 2);
        assert_eq!(REKEY_BYTES_THRESHOLD, 1024 * 1024 * 1024);
    }
}
