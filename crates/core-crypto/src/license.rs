use crate::EMBEDDED_PUBLIC_KEY;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicensePayload {
    pub license_id: String,
    pub owner: String,
    pub allowed_hwids: Vec<String>,
    pub issued_at: u64,
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedLicense {
    pub payload: LicensePayload,
    pub signature_hex: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LicenseError {
    #[error("invalid license format: {0}")]
    InvalidFormat(String),
    #[error("invalid embedded public key")]
    InvalidPublicKey,
    #[error("invalid signature encoding")]
    InvalidSignatureEncoding,
    #[error("license signature verification failed")]
    InvalidSignature,
    #[error("license has expired")]
    Expired,
    #[error("hardware ID '{0}' is not authorized by this license")]
    HwidMismatch(String),
}

/// Canonical byte representation of `LicensePayload` used for both signing and verification.
pub fn canonical_payload_bytes(payload: &LicensePayload) -> Result<Vec<u8>, LicenseError> {
    serde_json::to_vec(payload).map_err(|e| LicenseError::InvalidFormat(e.to_string()))
}

pub fn sign_license(
    payload: LicensePayload,
    signing_key: &SigningKey,
) -> Result<SignedLicense, LicenseError> {
    let bytes = canonical_payload_bytes(&payload)?;
    let sig: Signature = signing_key.sign(&bytes);
    Ok(SignedLicense {
        payload,
        signature_hex: hex::encode(sig.to_bytes()),
    })
}

pub fn verify_license_with_key(
    license_json: &str,
    current_hwid: &str,
    verifying_key: &VerifyingKey,
    now_unix: u64,
) -> Result<LicensePayload, LicenseError> {
    let signed: SignedLicense = serde_json::from_str(license_json)
        .map_err(|e| LicenseError::InvalidFormat(e.to_string()))?;

    let sig_bytes =
        hex::decode(signed.signature_hex.trim()).map_err(|_| LicenseError::InvalidSignatureEncoding)?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| LicenseError::InvalidSignatureEncoding)?;
    let signature = Signature::from_bytes(&sig_arr);

    let canonical = canonical_payload_bytes(&signed.payload)?;
    verifying_key
        .verify(&canonical, &signature)
        .map_err(|_| LicenseError::InvalidSignature)?;

    if let Some(expires_at) = signed.payload.expires_at {
        if now_unix > expires_at {
            return Err(LicenseError::Expired);
        }
    }

    let normalized = current_hwid.trim();
    if !signed
        .payload
        .allowed_hwids
        .iter()
        .any(|h| h.trim().eq_ignore_ascii_case(normalized))
    {
        return Err(LicenseError::HwidMismatch(normalized.to_string()));
    }

    Ok(signed.payload)
}

pub fn verify_license(license_json: &str, current_hwid: &str) -> Result<LicensePayload, LicenseError> {
    let verifying_key = VerifyingKey::from_bytes(&EMBEDDED_PUBLIC_KEY)
        .map_err(|_| LicenseError::InvalidPublicKey)?;
    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    verify_license_with_key(license_json, current_hwid, &verifying_key, now_unix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn sample_payload() -> LicensePayload {
        LicensePayload {
            license_id: "LIC-2026-0001".to_string(),
            owner: "Ly Minh Khang".to_string(),
            allowed_hwids: vec![
                "LD-AAAA-BBBB-CCCC-DDDD".to_string(),
                "LD-1111-2222-3333-4444".to_string(),
            ],
            issued_at: 1_700_000_000,
            expires_at: Some(2_000_000_000),
        }
    }

    #[test]
    fn valid_license_passes_for_authorized_hwid() {
        let sk = SigningKey::generate(&mut OsRng);
        let vk = sk.verifying_key();
        let signed = sign_license(sample_payload(), &sk).unwrap();
        let json = serde_json::to_string_pretty(&signed).unwrap();

        let verified = verify_license_with_key(&json, "LD-AAAA-BBBB-CCCC-DDDD", &vk, 1_800_000_000)
            .expect("valid license should pass");
        assert_eq!(verified.owner, "Ly Minh Khang");
    }

    #[test]
    fn wrong_hwid_fails() {
        let sk = SigningKey::generate(&mut OsRng);
        let vk = sk.verifying_key();
        let signed = sign_license(sample_payload(), &sk).unwrap();
        let json = serde_json::to_string(&signed).unwrap();

        let err = verify_license_with_key(&json, "LD-9999-9999-9999-9999", &vk, 1_800_000_000)
            .unwrap_err();
        assert!(matches!(err, LicenseError::HwidMismatch(_)));
    }

    #[test]
    fn tampered_payload_fails_signature_check() {
        let sk = SigningKey::generate(&mut OsRng);
        let vk = sk.verifying_key();
        let mut signed = sign_license(sample_payload(), &sk).unwrap();
        signed
            .payload
            .allowed_hwids
            .push("LD-HACK-HACK-HACK-HACK".to_string());
        let json = serde_json::to_string(&signed).unwrap();

        let err = verify_license_with_key(&json, "LD-HACK-HACK-HACK-HACK", &vk, 1_800_000_000)
            .unwrap_err();
        assert_eq!(err, LicenseError::InvalidSignature);
    }

    #[test]
    fn expired_license_fails() {
        let sk = SigningKey::generate(&mut OsRng);
        let vk = sk.verifying_key();
        let signed = sign_license(sample_payload(), &sk).unwrap();
        let json = serde_json::to_string(&signed).unwrap();

        let err = verify_license_with_key(&json, "LD-AAAA-BBBB-CCCC-DDDD", &vk, 2_000_000_001)
            .unwrap_err();
        assert_eq!(err, LicenseError::Expired);
    }
}
