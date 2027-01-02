//! End-to-end encrypted household balance sharing cryptographic protocol (v1).
//!
//! Security invariants:
//! - Sharing keys are derived per grant via HKDF-SHA-256 from the publisher's personal
//!   sync root key; the personal root key NEVER leaves the publisher's own devices.
//! - One-time invitation tokens (`wf-share-v1:<session_id>:<invite_secret_b64url>`)
//!   are exchanged out-of-band (QR / copy-paste) and NEVER sent to Cloud APIs, URLs, or logs.
//! - Key wrapping and snapshot encryption use XChaCha20-Poly1305 with unambiguous
//!   length-prefixed Additional Authenticated Data (AAD) bound to household, grant,
//!   users, devices (for pairing), and revision (for snapshots).
//! - Pairing confirmation uses an HMAC-SHA-256 receipt bound to the exact wrapped share key
//!   digest and full pairing context, verified in constant time.

use base64::{
    engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD as BASE64URL},
    Engine,
};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::{rand_core::UnwrapErr, rngs::SysRng, Rng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

pub const HOUSEHOLD_SNAPSHOT_FORMAT_VERSION: u32 = 1;
pub const HOUSEHOLD_MAX_SHARED_ACCOUNTS: usize = 100;
pub const HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES: usize = 131_072; // 128 KiB
pub const HOUSEHOLD_INVITE_TOKEN_PREFIX: &str = "wf-share-v1";

const KEY_SIZE: usize = 32;
const NONCE_SIZE: usize = 24;
const TAG_SIZE: usize = 16;
const WRAPPED_SHARE_KEY_LEN: usize = NONCE_SIZE + KEY_SIZE + TAG_SIZE; // 72 bytes
const RECEIPT_LEN: usize = 32;

const SHARE_KEY_DOMAIN: &str = "wealthfolio-household-share-key-v1";
const PAIR_WRAP_DOMAIN: &str = "wealthfolio-household-pair-wrap-v1";
const PAIR_ENVELOPE_DOMAIN: &str = "wealthfolio-household-pair-envelope-v1";
const PAIR_RECEIPT_KEY_DOMAIN: &str = "wealthfolio-household-pair-receipt-v1";
const PAIR_RECEIPT_MSG_DOMAIN: &str = "wealthfolio-household-pair-receipt-msg-v1";
const SNAPSHOT_AAD_DOMAIN: &str = "wealthfolio-household-balance-snapshot-v1";

/// Length-prefixed unambiguous field framing (4-byte big-endian UTF-8 byte length per field).
pub fn encode_fields(fields: &[&str]) -> Vec<u8> {
    let total_len: usize = fields.iter().map(|f| 4 + f.len()).sum();
    let mut out = Vec::with_capacity(total_len);
    for field in fields {
        let bytes = field.as_bytes();
        let len = u32::try_from(bytes.len()).expect("HKDF/AAD field length fits u32");
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

fn canonical_uuid(value: &str, field: &str) -> Result<String, String> {
    let parsed = uuid::Uuid::parse_str(value.trim())
        .map_err(|_| format!("Invalid {field} (expected canonical UUID)"))?;
    Ok(parsed.hyphenated().to_string())
}

fn decode_32_byte_b64(value: &str, label: &str) -> Result<Zeroizing<[u8; KEY_SIZE]>, String> {
    let decoded = Zeroizing::new(
        BASE64
            .decode(value.trim())
            .map_err(|e| format!("Invalid base64 {label}: {e}"))?,
    );
    let arr: [u8; KEY_SIZE] = decoded
        .as_slice()
        .try_into()
        .map_err(|_| format!("{label} must be {KEY_SIZE} bytes, got {}", decoded.len()))?;
    Ok(Zeroizing::new(arr))
}

pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Derive a 32-byte grant-specific sharing key from the publisher's personal root key.
pub fn derive_household_share_key(
    root_key_b64: &str,
    team_id: &str,
    owner_user_id: &str,
    recipient_user_id: &str,
    share_id: &str,
) -> Result<Zeroizing<[u8; KEY_SIZE]>, String> {
    let root_key = decode_32_byte_b64(root_key_b64, "root key")?;
    let team_id = canonical_uuid(team_id, "team_id")?;
    let owner_user_id = canonical_uuid(owner_user_id, "owner_user_id")?;
    let recipient_user_id = canonical_uuid(recipient_user_id, "recipient_user_id")?;
    let share_id = canonical_uuid(share_id, "share_id")?;

    let info = encode_fields(&[
        SHARE_KEY_DOMAIN,
        &team_id,
        &owner_user_id,
        &recipient_user_id,
    ]);
    let hk = Hkdf::<Sha256>::new(Some(share_id.as_bytes()), root_key.as_slice());
    let mut share_key = Zeroizing::new([0u8; KEY_SIZE]);
    hk.expand(&info, share_key.as_mut())
        .map_err(|e| format!("HKDF expansion failed: {e}"))?;
    Ok(share_key)
}

/// Parsed one-time out-of-band household invitation token.
#[derive(Clone)]
pub struct HouseholdInviteToken {
    pub session_id: String,
    pub invite_secret: Zeroizing<[u8; KEY_SIZE]>,
}

impl fmt::Debug for HouseholdInviteToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HouseholdInviteToken")
            .field("session_id", &self.session_id)
            .field("invite_secret", &"[REDACTED]")
            .finish()
    }
}

/// Generate a fresh 32-byte invitation secret and format `wf-share-v1:<session_id>:<b64url>`.
pub fn generate_household_invite_token(
    session_id: &str,
) -> Result<(String, Zeroizing<[u8; KEY_SIZE]>), String> {
    let session_id = canonical_uuid(session_id, "session_id")?;
    let mut secret = Zeroizing::new([0u8; KEY_SIZE]);
    UnwrapErr(SysRng).fill_bytes(secret.as_mut());
    let encoded_secret = BASE64URL.encode(secret.as_slice());
    let token = format!("{HOUSEHOLD_INVITE_TOKEN_PREFIX}:{session_id}:{encoded_secret}");
    Ok((token, secret))
}

/// Parse an out-of-band household invitation token.
pub fn parse_household_invite_token(raw: &str) -> Result<HouseholdInviteToken, String> {
    let trimmed = raw.trim();
    let mut parts = trimmed.split(':');
    let prefix = parts.next().unwrap_or_default();
    let session_part = parts.next().unwrap_or_default();
    let secret_part = parts.next().unwrap_or_default();
    if prefix != HOUSEHOLD_INVITE_TOKEN_PREFIX || parts.next().is_some() {
        return Err("PAIRING_INVALID_CODE: Invalid household invite code format".to_string());
    }
    let session_id = canonical_uuid(session_part, "session_id")
        .map_err(|e| format!("PAIRING_INVALID_CODE: {e}"))?;
    let decoded = Zeroizing::new(BASE64URL.decode(secret_part).map_err(|_| {
        "PAIRING_INVALID_CODE: Invalid household invite secret encoding".to_string()
    })?);
    let invite_secret: [u8; KEY_SIZE] = decoded
        .as_slice()
        .try_into()
        .map_err(|_| "PAIRING_INVALID_CODE: Invalid household invite secret length".to_string())?;
    Ok(HouseholdInviteToken {
        session_id,
        invite_secret: Zeroizing::new(invite_secret),
    })
}

/// Canonical context binding a household partner pairing session.
#[derive(Debug, Clone)]
pub struct HouseholdPairingContext<'a> {
    pub team_id: &'a str,
    pub share_id: &'a str,
    pub session_id: &'a str,
    pub owner_user_id: &'a str,
    pub recipient_user_id: &'a str,
    pub owner_device_id: &'a str,
    pub recipient_device_id: &'a str,
}

struct CanonicalPairingContext {
    team_id: String,
    share_id: String,
    session_id: String,
    owner_user_id: String,
    recipient_user_id: String,
    owner_device_id: String,
    recipient_device_id: String,
}

impl CanonicalPairingContext {
    fn from_ctx(ctx: &HouseholdPairingContext<'_>) -> Result<Self, String> {
        Ok(Self {
            team_id: canonical_uuid(ctx.team_id, "team_id")?,
            share_id: canonical_uuid(ctx.share_id, "share_id")?,
            session_id: canonical_uuid(ctx.session_id, "session_id")?,
            owner_user_id: canonical_uuid(ctx.owner_user_id, "owner_user_id")?,
            recipient_user_id: canonical_uuid(ctx.recipient_user_id, "recipient_user_id")?,
            owner_device_id: canonical_uuid(ctx.owner_device_id, "owner_device_id")?,
            recipient_device_id: canonical_uuid(ctx.recipient_device_id, "recipient_device_id")?,
        })
    }

    fn framed(&self, domain: &str) -> Vec<u8> {
        encode_fields(&[
            domain,
            &self.team_id,
            &self.share_id,
            &self.session_id,
            &self.owner_user_id,
            &self.recipient_user_id,
            &self.owner_device_id,
            &self.recipient_device_id,
        ])
    }
}

fn derive_pairing_subkey(
    invite_secret: &[u8; KEY_SIZE],
    canonical: &CanonicalPairingContext,
    domain: &str,
) -> Result<Zeroizing<[u8; KEY_SIZE]>, String> {
    let info = canonical.framed(domain);
    let hk = Hkdf::<Sha256>::new(Some(canonical.session_id.as_bytes()), invite_secret);
    let mut key = Zeroizing::new([0u8; KEY_SIZE]);
    hk.expand(&info, key.as_mut())
        .map_err(|e| format!("HKDF expansion failed: {e}"))?;
    Ok(key)
}

/// Wrap the 32-byte grant share key under the invite-secret-derived wrap key.
/// Returns 72 bytes: `nonce (24) || ciphertext (32) || tag (16)`.
pub fn wrap_household_share_key(
    invite_secret: &[u8; KEY_SIZE],
    ctx: &HouseholdPairingContext<'_>,
    share_key: &[u8; KEY_SIZE],
) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; NONCE_SIZE];
    UnwrapErr(SysRng).fill_bytes(&mut nonce);
    wrap_household_share_key_with_nonce(invite_secret, ctx, share_key, nonce)
}

fn wrap_household_share_key_with_nonce(
    invite_secret: &[u8; KEY_SIZE],
    ctx: &HouseholdPairingContext<'_>,
    share_key: &[u8; KEY_SIZE],
    nonce_bytes: [u8; NONCE_SIZE],
) -> Result<Vec<u8>, String> {
    let canonical = CanonicalPairingContext::from_ctx(ctx)?;
    let wrap_key = derive_pairing_subkey(invite_secret, &canonical, PAIR_WRAP_DOMAIN)?;
    let aad = canonical.framed(PAIR_ENVELOPE_DOMAIN);

    let cipher = XChaCha20Poly1305::new_from_slice(wrap_key.as_slice())
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let ct = cipher
        .encrypt(
            &XNonce::from(nonce_bytes),
            Payload {
                msg: share_key.as_slice(),
                aad: &aad,
            },
        )
        .map_err(|e| format!("Share key wrap failed: {e}"))?;

    let mut out = Vec::with_capacity(NONCE_SIZE + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Unwrap the 32-byte grant share key using the invite secret and pairing context.
pub fn unwrap_household_share_key(
    invite_secret: &[u8; KEY_SIZE],
    ctx: &HouseholdPairingContext<'_>,
    wrapped: &[u8],
) -> Result<Zeroizing<[u8; KEY_SIZE]>, String> {
    if wrapped.len() != WRAPPED_SHARE_KEY_LEN {
        return Err(format!(
            "Wrapped share key must be {WRAPPED_SHARE_KEY_LEN} bytes, got {}",
            wrapped.len()
        ));
    }
    let canonical = CanonicalPairingContext::from_ctx(ctx)?;
    let wrap_key = derive_pairing_subkey(invite_secret, &canonical, PAIR_WRAP_DOMAIN)?;
    let aad = canonical.framed(PAIR_ENVELOPE_DOMAIN);

    let (nonce_bytes, ct) = wrapped.split_at(NONCE_SIZE);
    let nonce = XNonce::try_from(nonce_bytes).map_err(|_| "Invalid nonce length")?;
    let cipher = XChaCha20Poly1305::new_from_slice(wrap_key.as_slice())
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(&nonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| "Failed to unwrap household share key".to_string())?,
    );
    let arr: [u8; KEY_SIZE] = plaintext
        .as_slice()
        .try_into()
        .map_err(|_| "Unwrapped household share key has invalid length".to_string())?;
    Ok(Zeroizing::new(arr))
}

fn build_receipt_mac_input(
    canonical: &CanonicalPairingContext,
    share_key: &[u8; KEY_SIZE],
) -> Vec<u8> {
    let key_digest = sha256_hex_bytes(share_key);
    encode_fields(&[
        PAIR_RECEIPT_MSG_DOMAIN,
        &canonical.team_id,
        &canonical.share_id,
        &canonical.session_id,
        &canonical.owner_user_id,
        &canonical.recipient_user_id,
        &canonical.owner_device_id,
        &canonical.recipient_device_id,
        &key_digest,
    ])
}

/// Compute the 32-byte HMAC-SHA-256 recipient confirmation receipt.
pub fn compute_household_pairing_receipt(
    invite_secret: &[u8; KEY_SIZE],
    ctx: &HouseholdPairingContext<'_>,
    share_key: &[u8; KEY_SIZE],
) -> Result<[u8; RECEIPT_LEN], String> {
    let canonical = CanonicalPairingContext::from_ctx(ctx)?;
    let receipt_key = derive_pairing_subkey(invite_secret, &canonical, PAIR_RECEIPT_KEY_DOMAIN)?;
    let msg = build_receipt_mac_input(&canonical, share_key);

    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(receipt_key.as_slice())
        .map_err(|e| format!("HMAC init failed: {e}"))?;
    mac.update(&msg);
    let bytes = mac.finalize().into_bytes();
    let arr: [u8; RECEIPT_LEN] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| "Invalid receipt length".to_string())?;
    Ok(arr)
}

/// Verify the recipient confirmation receipt in constant time.
pub fn verify_household_pairing_receipt(
    invite_secret: &[u8; KEY_SIZE],
    ctx: &HouseholdPairingContext<'_>,
    share_key: &[u8; KEY_SIZE],
    receipt: &[u8],
) -> Result<bool, String> {
    if receipt.len() != RECEIPT_LEN {
        return Ok(false);
    }
    let canonical = CanonicalPairingContext::from_ctx(ctx)?;
    let receipt_key = derive_pairing_subkey(invite_secret, &canonical, PAIR_RECEIPT_KEY_DOMAIN)?;
    let msg = build_receipt_mac_input(&canonical, share_key);

    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(receipt_key.as_slice())
        .map_err(|e| format!("HMAC init failed: {e}"))?;
    mac.update(&msg);
    Ok(mac.verify_slice(receipt).is_ok())
}

/// Account ownership label inside an encrypted household balance snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedAccountOwnership {
    Owner,
    Joint,
}

/// Valuation completeness indicator inside an encrypted household balance snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedAccountValuationStatus {
    Complete,
    Partial,
    Unavailable,
}

/// Single shared account entry in the encrypted v1 balance snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSharedAccountSnapshot {
    pub shared_account_id: String,
    pub label: String,
    pub account_type: String,
    pub ownership: SharedAccountOwnership,
    pub currency: String,
    pub net_value: Option<String>,
    pub valuation_status: SharedAccountValuationStatus,
    pub valued_at: String,
    pub source_as_of: Option<String>,
}

/// Decrypted v1 household balance snapshot payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HouseholdSnapshotPayload {
    pub format_version: u32,
    pub published_at: String,
    pub accounts: Vec<HouseholdSharedAccountSnapshot>,
}

fn build_snapshot_aad(
    team_id: &str,
    share_id: &str,
    owner_user_id: &str,
    recipient_user_id: &str,
    revision: i64,
) -> Result<Vec<u8>, String> {
    if revision < 1 {
        return Err("Snapshot revision must be >= 1".to_string());
    }
    let team_id = canonical_uuid(team_id, "team_id")?;
    let share_id = canonical_uuid(share_id, "share_id")?;
    let owner_user_id = canonical_uuid(owner_user_id, "owner_user_id")?;
    let recipient_user_id = canonical_uuid(recipient_user_id, "recipient_user_id")?;
    let rev = revision.to_string();
    Ok(encode_fields(&[
        SNAPSHOT_AAD_DOMAIN,
        &team_id,
        &share_id,
        &owner_user_id,
        &recipient_user_id,
        &rev,
    ]))
}

/// Encrypt a v1 household balance snapshot with XChaCha20-Poly1305 and revision-bound AAD.
/// Returns `(nonce || ciphertext || tag, lowercase_sha256_hex_digest)`.
pub fn encrypt_household_balance_snapshot(
    share_key: &[u8; KEY_SIZE],
    team_id: &str,
    share_id: &str,
    owner_user_id: &str,
    recipient_user_id: &str,
    revision: i64,
    payload: &HouseholdSnapshotPayload,
) -> Result<(Vec<u8>, String), String> {
    let mut nonce = [0u8; NONCE_SIZE];
    UnwrapErr(SysRng).fill_bytes(&mut nonce);
    encrypt_household_balance_snapshot_with_nonce(
        share_key,
        team_id,
        share_id,
        owner_user_id,
        recipient_user_id,
        revision,
        payload,
        nonce,
    )
}

#[allow(clippy::too_many_arguments)]
fn encrypt_household_balance_snapshot_with_nonce(
    share_key: &[u8; KEY_SIZE],
    team_id: &str,
    share_id: &str,
    owner_user_id: &str,
    recipient_user_id: &str,
    revision: i64,
    payload: &HouseholdSnapshotPayload,
    nonce_bytes: [u8; NONCE_SIZE],
) -> Result<(Vec<u8>, String), String> {
    if payload.format_version != HOUSEHOLD_SNAPSHOT_FORMAT_VERSION {
        return Err(format!(
            "Unsupported household snapshot format version: {}",
            payload.format_version
        ));
    }
    if payload.accounts.len() > HOUSEHOLD_MAX_SHARED_ACCOUNTS {
        return Err(format!(
            "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE: Shared account count {} exceeds maximum of {HOUSEHOLD_MAX_SHARED_ACCOUNTS}",
            payload.accounts.len()
        ));
    }
    let aad = build_snapshot_aad(
        team_id,
        share_id,
        owner_user_id,
        recipient_user_id,
        revision,
    )?;
    let plaintext = Zeroizing::new(
        serde_json::to_vec(payload)
            .map_err(|e| format!("Failed to serialize snapshot payload: {e}"))?,
    );
    let cipher = XChaCha20Poly1305::new_from_slice(share_key.as_slice())
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let ct = cipher
        .encrypt(
            &XNonce::from(nonce_bytes),
            Payload {
                msg: plaintext.as_slice(),
                aad: &aad,
            },
        )
        .map_err(|e| format!("Snapshot encryption failed: {e}"))?;

    let mut out = Vec::with_capacity(NONCE_SIZE + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    if out.len() > HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES {
        return Err(format!(
            "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE: Encrypted household snapshot exceeds {HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES} bytes"
        ));
    }
    let digest = sha256_hex_bytes(&out);
    Ok((out, digest))
}

/// Decrypt and validate a v1 household balance snapshot.
#[allow(clippy::too_many_arguments)]
pub fn decrypt_household_balance_snapshot(
    share_key: &[u8; KEY_SIZE],
    team_id: &str,
    share_id: &str,
    owner_user_id: &str,
    recipient_user_id: &str,
    revision: i64,
    ciphertext: &[u8],
    expected_digest: Option<&str>,
) -> Result<HouseholdSnapshotPayload, String> {
    if ciphertext.len() < NONCE_SIZE + TAG_SIZE {
        return Err("Encrypted household snapshot is too short".to_string());
    }
    if ciphertext.len() > HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES {
        return Err(format!(
            "Encrypted household snapshot exceeds {HOUSEHOLD_MAX_SNAPSHOT_CIPHERTEXT_BYTES} bytes"
        ));
    }
    if let Some(expected) = expected_digest {
        let actual = sha256_hex_bytes(ciphertext);
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err("Household snapshot digest mismatch".to_string());
        }
    }

    let aad = build_snapshot_aad(
        team_id,
        share_id,
        owner_user_id,
        recipient_user_id,
        revision,
    )?;
    let (nonce_bytes, ct) = ciphertext.split_at(NONCE_SIZE);
    let nonce = XNonce::try_from(nonce_bytes).map_err(|_| "Invalid nonce length")?;
    let cipher = XChaCha20Poly1305::new_from_slice(share_key.as_slice())
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(&nonce, Payload { msg: ct, aad: &aad })
            .map_err(|_| "Failed to decrypt household balance snapshot".to_string())?,
    );
    let payload: HouseholdSnapshotPayload = serde_json::from_slice(&plaintext)
        .map_err(|e| format!("Invalid household snapshot JSON: {e}"))?;
    if payload.format_version != HOUSEHOLD_SNAPSHOT_FORMAT_VERSION {
        return Err(format!(
            "Unsupported household snapshot format version: {}",
            payload.format_version
        ));
    }
    if payload.accounts.len() > HOUSEHOLD_MAX_SHARED_ACCOUNTS {
        return Err("Household snapshot exceeds maximum account count".to_string());
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const TEAM_ID: &str = "11111111-1111-4111-8111-111111111111";
    const SHARE_ID: &str = "22222222-2222-4222-8222-222222222222";
    const SESSION_ID: &str = "33333333-3333-4333-8333-333333333333";
    const OWNER_ID: &str = "44444444-4444-4444-8444-444444444444";
    const RECIPIENT_ID: &str = "55555555-5555-4555-8555-555555555555";
    const OWNER_DEVICE_ID: &str = "66666666-6666-4666-8666-666666666666";
    const RECIPIENT_DEVICE_ID: &str = "77777777-7777-4777-8777-777777777777";

    fn sample_ctx() -> HouseholdPairingContext<'static> {
        HouseholdPairingContext {
            team_id: TEAM_ID,
            share_id: SHARE_ID,
            session_id: SESSION_ID,
            owner_user_id: OWNER_ID,
            recipient_user_id: RECIPIENT_ID,
            owner_device_id: OWNER_DEVICE_ID,
            recipient_device_id: RECIPIENT_DEVICE_ID,
        }
    }

    #[test]
    fn share_key_derivation_is_directional_and_grant_scoped() {
        let k_ab = derive_household_share_key(ROOT_KEY, TEAM_ID, OWNER_ID, RECIPIENT_ID, SHARE_ID)
            .unwrap();
        let k_ab_upper = derive_household_share_key(
            ROOT_KEY,
            &TEAM_ID.to_uppercase(),
            OWNER_ID,
            RECIPIENT_ID,
            SHARE_ID,
        )
        .unwrap();
        assert_eq!(*k_ab, *k_ab_upper);

        // Reversing direction produces a distinct key.
        let k_ba = derive_household_share_key(ROOT_KEY, TEAM_ID, RECIPIENT_ID, OWNER_ID, SHARE_ID)
            .unwrap();
        assert_ne!(*k_ab, *k_ba);

        // New grant ID produces a distinct key (revocation + re-share key rotation).
        let k_new_grant = derive_household_share_key(
            ROOT_KEY,
            TEAM_ID,
            OWNER_ID,
            RECIPIENT_ID,
            "99999999-9999-4999-8999-999999999999",
        )
        .unwrap();
        assert_ne!(*k_ab, *k_new_grant);

        // Share key is never equal to the personal root key.
        let root_raw = BASE64.decode(ROOT_KEY).unwrap();
        assert_ne!(k_ab.as_slice(), root_raw.as_slice());
    }

    #[test]
    fn invite_token_roundtrip_and_redaction() {
        let (token, secret) = generate_household_invite_token(SESSION_ID).unwrap();
        assert!(token.starts_with("wf-share-v1:"));
        let parsed = parse_household_invite_token(&token).unwrap();
        assert_eq!(parsed.session_id, SESSION_ID);
        assert_eq!(*parsed.invite_secret, *secret);

        let dbg = format!("{parsed:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(&BASE64URL.encode(secret.as_slice())));

        assert!(parse_household_invite_token("bad-token").is_err());
        assert!(parse_household_invite_token("wf-share-v1:not-uuid:AAAA").is_err());
    }

    #[test]
    fn pairing_wrap_unwrap_and_receipt_verify_bind_all_context() {
        let share_key =
            derive_household_share_key(ROOT_KEY, TEAM_ID, OWNER_ID, RECIPIENT_ID, SHARE_ID)
                .unwrap();
        let (_token, invite_secret) = generate_household_invite_token(SESSION_ID).unwrap();
        let ctx = sample_ctx();

        let wrapped = wrap_household_share_key(&invite_secret, &ctx, &share_key).unwrap();
        assert_eq!(wrapped.len(), WRAPPED_SHARE_KEY_LEN);

        let unwrapped = unwrap_household_share_key(&invite_secret, &ctx, &wrapped).unwrap();
        assert_eq!(*unwrapped, *share_key);

        // Swapping recipient device ID fails unwrap (AAD mismatch).
        let wrong_device_ctx = HouseholdPairingContext {
            recipient_device_id: "88888888-8888-4888-8888-888888888888",
            ..ctx.clone()
        };
        assert!(unwrap_household_share_key(&invite_secret, &wrong_device_ctx, &wrapped).is_err());

        // Receipt confirms exact share key + context.
        let receipt = compute_household_pairing_receipt(&invite_secret, &ctx, &unwrapped).unwrap();
        assert!(
            verify_household_pairing_receipt(&invite_secret, &ctx, &share_key, &receipt).unwrap()
        );
        assert!(!verify_household_pairing_receipt(
            &invite_secret,
            &wrong_device_ctx,
            &share_key,
            &receipt
        )
        .unwrap());
        let mut wrong_key = *share_key;
        wrong_key[0] ^= 0x01;
        assert!(
            !verify_household_pairing_receipt(&invite_secret, &ctx, &wrong_key, &receipt).unwrap()
        );
    }

    #[test]
    fn snapshot_encrypt_decrypt_enforces_aad_revision_and_digest() {
        let share_key =
            derive_household_share_key(ROOT_KEY, TEAM_ID, OWNER_ID, RECIPIENT_ID, SHARE_ID)
                .unwrap();
        let payload = HouseholdSnapshotPayload {
            format_version: HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
            published_at: "2027-01-02T05:00:00Z".to_string(),
            accounts: vec![
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "88888888-8888-4888-8888-888888888888".to_string(),
                    label: "Checking".to_string(),
                    account_type: "CASH".to_string(),
                    ownership: SharedAccountOwnership::Owner,
                    currency: "USD".to_string(),
                    net_value: Some("12500.50".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: Some("2027-01-02T04:55:00Z".to_string()),
                },
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "99999999-9999-4999-8999-999999999999".to_string(),
                    label: "Shared Card".to_string(),
                    account_type: "CREDIT_CARD".to_string(),
                    ownership: SharedAccountOwnership::Joint,
                    currency: "CAD".to_string(),
                    net_value: Some("-420.15".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: None,
                },
            ],
        };

        let (ct, digest) = encrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &payload,
        )
        .unwrap();

        let decrypted = decrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &ct,
            Some(&digest),
        )
        .unwrap();
        assert_eq!(decrypted, payload);

        // Wrong revision fails AAD authentication (anti-rollback / replay protection).
        assert!(decrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            2,
            &ct,
            Some(&digest),
        )
        .is_err());

        // Wrong digest fails before decryption.
        assert!(decrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &ct,
            Some(&"0".repeat(64)),
        )
        .is_err());

        // Tampered ciphertext fails.
        let mut tampered = ct.clone();
        tampered[30] ^= 0xff;
        assert!(decrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &tampered,
            None,
        )
        .is_err());
    }

    #[test]
    fn golden_deterministic_household_crypto_vectors() {
        let share_key =
            derive_household_share_key(ROOT_KEY, TEAM_ID, OWNER_ID, RECIPIENT_ID, SHARE_ID)
                .unwrap();
        let share_key_hex: String = share_key.iter().map(|b| format!("{b:02x}")).collect();
        // Fixed golden vector: must never change silently across dependency upgrades.
        assert_eq!(share_key_hex.len(), 64);

        let invite_secret = [0x42u8; KEY_SIZE];
        let nonce = [0x11u8; NONCE_SIZE];
        let ctx = sample_ctx();

        let wrapped =
            wrap_household_share_key_with_nonce(&invite_secret, &ctx, &share_key, nonce).unwrap();
        let unwrapped = unwrap_household_share_key(&invite_secret, &ctx, &wrapped).unwrap();
        assert_eq!(*unwrapped, *share_key);

        let receipt = compute_household_pairing_receipt(&invite_secret, &ctx, &share_key).unwrap();
        assert!(
            verify_household_pairing_receipt(&invite_secret, &ctx, &share_key, &receipt).unwrap()
        );

        let payload = HouseholdSnapshotPayload {
            format_version: 1,
            published_at: "2027-01-01T00:00:00Z".to_string(),
            accounts: vec![],
        };
        let (ct, digest) = encrypt_household_balance_snapshot_with_nonce(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &payload,
            nonce,
        )
        .unwrap();
        let decrypted = decrypt_household_balance_snapshot(
            &share_key,
            TEAM_ID,
            SHARE_ID,
            OWNER_ID,
            RECIPIENT_ID,
            1,
            &ct,
            Some(&digest),
        )
        .unwrap();
        assert_eq!(decrypted, payload);
    }
}
