//! Per-device Ed25519 signing keys, canonical Pairing v2 / bind transcripts,
//! and stateless RFC 9421-aligned HTTP request signing.
//!
//! Every canonical payload defined here matches `apps/api/src/device-sync/device-signing.ts`
//! in Wealthfolio Cloud byte-for-byte (verified via shared golden vectors).

use base64::{
    engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD as BASE64URL},
    Engine,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::{rand_core::UnwrapErr, rngs::SysRng, Rng};
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use wealthfolio_core::secrets::{SecretStore, DEVICE_SIGNING_KEY};
use zeroize::Zeroizing;

pub const DEVICE_SIG_HEADER: &str = "x-wf-sig";
pub const DEVICE_SIG_INPUT_HEADER: &str = "x-wf-sig-input";
pub const DEVICE_CONTENT_DIGEST_HEADER: &str = "x-wf-content-digest";

const ED25519_KEY_BYTES: usize = 32;
const ED25519_SIG_BYTES: usize = 64;

const REQUIRED_SIG_COMPONENTS: &str =
    "(\"@method\" \"@path\" \"@query\" \"x-wf-device-id\" \"x-wf-content-digest\")";

/// Strict 7-component RFC 9421 signing profile required by `/api/v1/brokerage/*`
/// and recoverable `POST /api/v1/sync/team/keys/reset`.
/// Must match Cloud `BROKERAGE_REQUIRED_SIG_COMPONENTS` byte-for-byte.
pub const BROKERAGE_REQUIRED_SIG_COMPONENTS: &str = "(\"@method\" \"@authority\" \"@path\" \"@query\" \"authorization\" \"x-wf-device-id\" \"x-wf-content-digest\")";

/// Per-device Ed25519 signing key pair.
///
/// `ed25519_dalek::SigningKey` zeroes its secret scalar on drop (`zeroize` feature).
#[derive(Clone)]
pub struct DeviceSigningKeyPair {
    signing_key: SigningKey,
}

impl fmt::Debug for DeviceSigningKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceSigningKeyPair")
            .field("public_key", &self.public_key_b64())
            .field("key_id", &self.key_id())
            .field("secret_key", &"[REDACTED]")
            .finish()
    }
}

impl DeviceSigningKeyPair {
    /// Generate a fresh random Ed25519 signing keypair using OS CSPRNG.
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; ED25519_KEY_BYTES]);
        UnwrapErr(SysRng).fill_bytes(seed.as_mut());
        Self {
            signing_key: SigningKey::from_bytes(&seed),
        }
    }

    /// Reconstruct from a raw 32-byte seed.
    pub fn from_seed_bytes(seed: &[u8; ED25519_KEY_BYTES]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(seed),
        }
    }

    /// Reconstruct from canonical standard base64 of the 32-byte seed.
    pub fn from_seed_b64(seed_b64: &str) -> Result<Self, String> {
        let decoded = decode_strict_base64(seed_b64, ED25519_KEY_BYTES)?;
        let mut seed = Zeroizing::new([0u8; ED25519_KEY_BYTES]);
        seed.copy_from_slice(decoded.as_slice());
        Ok(Self::from_seed_bytes(&seed))
    }

    /// Serialize the 32-byte seed to standard base64 for persistence in `SecretStore`.
    pub fn seed_b64(&self) -> Zeroizing<String> {
        let seed = Zeroizing::new(self.signing_key.to_bytes());
        Zeroizing::new(BASE64.encode(seed.as_slice()))
    }

    /// Canonical standard base64 of the 32-byte Ed25519 public key (44 ASCII chars).
    pub fn public_key_b64(&self) -> String {
        BASE64.encode(self.signing_key.verifying_key().to_bytes())
    }

    /// Deterministic 22-char base64url key identifier:
    /// `base64url_nopad(SHA-256(raw_32_byte_pubkey)[0..16])`.
    pub fn key_id(&self) -> String {
        derive_signing_key_id_bytes(&self.signing_key.verifying_key().to_bytes())
    }

    /// Sign `message` and return standard base64 of the 64-byte Ed25519 signature.
    pub fn sign_b64(&self, message: &[u8]) -> String {
        let sig = self.signing_key.sign(message);
        BASE64.encode(sig.to_bytes())
    }
}

/// Strictly decode canonical standard base64 of exact byte length.
fn decode_strict_base64(value: &str, expected_bytes: usize) -> Result<Zeroizing<Vec<u8>>, String> {
    if value.is_empty() {
        return Err("Base64 value cannot be empty".to_string());
    }
    let decoded = Zeroizing::new(
        BASE64
            .decode(value)
            .map_err(|_| "Invalid base64 encoding".to_string())?,
    );
    if decoded.len() != expected_bytes {
        return Err(format!(
            "Expected {} bytes, got {}",
            expected_bytes,
            decoded.len()
        ));
    }
    // Reject non-canonical base64 (e.g. non-zero trailing padding bits or whitespace).
    let canonical = Zeroizing::new(BASE64.encode(decoded.as_slice()));
    if canonical.as_str() != value {
        return Err("Non-canonical base64 encoding".to_string());
    }
    Ok(decoded)
}

/// Validate a canonical base64-encoded 32-byte Ed25519 public key.
pub fn validate_ed25519_public_key(public_key_b64: &str) -> Result<VerifyingKey, String> {
    let bytes = decode_strict_base64(public_key_b64, ED25519_KEY_BYTES)?;
    let arr: [u8; ED25519_KEY_BYTES] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| "Ed25519 public key must be 32 bytes".to_string())?;
    VerifyingKey::from_bytes(&arr)
        .map_err(|_| "Signing public key is not a valid Ed25519 point".to_string())
}

/// Derive the deterministic `keyid` from a canonical base64-encoded Ed25519 public key.
pub fn derive_signing_key_id(public_key_b64: &str) -> Result<String, String> {
    let key = validate_ed25519_public_key(public_key_b64)?;
    Ok(derive_signing_key_id_bytes(&key.to_bytes()))
}

fn derive_signing_key_id_bytes(raw_pubkey: &[u8; ED25519_KEY_BYTES]) -> String {
    let digest = Sha256::digest(raw_pubkey);
    BASE64URL.encode(&digest[..16])
}

/// Verify a base64-encoded 64-byte Ed25519 signature against a base64-encoded 32-byte public key.
pub fn verify_ed25519_signature(
    public_key_b64: &str,
    message: &[u8],
    signature_b64: &str,
) -> Result<(), String> {
    let verifying_key = validate_ed25519_public_key(public_key_b64)?;
    let sig_vec = decode_strict_base64(signature_b64, ED25519_SIG_BYTES)?;
    let sig_bytes: [u8; ED25519_SIG_BYTES] = sig_vec
        .as_slice()
        .try_into()
        .map_err(|_| "Ed25519 signature must be 64 bytes".to_string())?;
    let signature = Signature::from_bytes(&sig_bytes);
    verifying_key
        .verify_strict(message, &signature)
        .map_err(|_| "Ed25519 signature verification failed".to_string())
}

// ─────────────────────────────────────────────────────────────────────────────
// SecretStore Persistence
// ─────────────────────────────────────────────────────────────────────────────

/// Load the device's Ed25519 signing key from `SecretStore`, if present.
pub fn load_device_signing_key(
    store: &dyn SecretStore,
) -> Result<Option<DeviceSigningKeyPair>, String> {
    let Some(raw) = store
        .get_secret(DEVICE_SIGNING_KEY)
        .map_err(|e| e.public_error().error_code)?
        .map(Zeroizing::new)
    else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    DeviceSigningKeyPair::from_seed_b64(trimmed).map(Some)
}

/// Load the existing Ed25519 signing key from `SecretStore`, or generate and persist one.
pub fn load_or_create_device_signing_key(
    store: &dyn SecretStore,
) -> Result<DeviceSigningKeyPair, String> {
    if let Some(existing) = load_device_signing_key(store)? {
        return Ok(existing);
    }
    let keypair = DeviceSigningKeyPair::generate();
    let encoded = keypair.seed_b64();
    store
        .set_secret(DEVICE_SIGNING_KEY, &encoded)
        .map_err(|e| e.public_error().error_code)?;
    Ok(keypair)
}

/// Remove the stored Ed25519 signing key from `SecretStore` (if present).
pub fn clear_device_signing_key(store: &dyn SecretStore) -> Result<(), String> {
    let existing = store
        .get_secret(DEVICE_SIGNING_KEY)
        .map_err(|e| e.public_error().error_code)?
        .map(Zeroizing::new);
    if existing.is_some() {
        store
            .delete_secret(DEVICE_SIGNING_KEY)
            .map_err(|e| e.public_error().error_code)?;
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Canonical Signing Payloads (Byte-Compatible with Cloud device-signing.ts)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceBindPurpose {
    Bootstrap,
    BindSigningKey,
}

impl DeviceBindPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::BindSigningKey => "bind_signing_key",
        }
    }
}

pub struct DeviceBindParams<'a> {
    pub purpose: DeviceBindPurpose,
    pub team_id: &'a str,
    pub user_id: &'a str,
    pub device_id: &'a str,
    pub key_version: i32,
    pub challenge: &'a str,
    pub nonce: &'a str,
    pub signing_public_key: &'a str,
}

/// Canonical payload signed during first-device bootstrap or legacy device signing-key binding.
pub fn build_device_bind_message(params: &DeviceBindParams<'_>) -> Vec<u8> {
    format!(
        "wealthfolio-device-bind-v1\npurpose={}\nteam_id={}\nuser_id={}\ndevice_id={}\nkey_version={}\nchallenge={}\nnonce={}\nsigning_public_key={}",
        params.purpose.as_str(),
        params.team_id.to_ascii_lowercase(),
        params.user_id.to_ascii_lowercase(),
        params.device_id.to_ascii_lowercase(),
        params.key_version,
        params.challenge,
        params.nonce,
        params.signing_public_key,
    )
    .into_bytes()
}

pub struct PairingV2TranscriptParams<'a> {
    pub session_id: &'a str,
    pub key_version: i32,
    pub issuer_device_id: &'a str,
    pub claimer_device_id: &'a str,
    pub issuer_eph_pub: &'a str,
    pub claimer_eph_pub: &'a str,
    pub issuer_signing_pub: &'a str,
    pub claimer_signing_pub: &'a str,
}

/// Canonical Pairing v2 transcript binding session identity, epoch, both devices,
/// both X25519 ephemeral public keys, and both Ed25519 signing public keys.
pub fn build_pairing_v2_transcript(params: &PairingV2TranscriptParams<'_>) -> String {
    format!(
        "wealthfolio-pairing-v2\nsession_id={}\nkey_version={}\nissuer_device_id={}\nclaimer_device_id={}\nissuer_eph_pub={}\nclaimer_eph_pub={}\nissuer_signing_pub={}\nclaimer_signing_pub={}",
        params.session_id.to_ascii_lowercase(),
        params.key_version,
        params.issuer_device_id.to_ascii_lowercase(),
        params.claimer_device_id.to_ascii_lowercase(),
        params.issuer_eph_pub,
        params.claimer_eph_pub,
        params.issuer_signing_pub,
        params.claimer_signing_pub,
    )
}

/// Canonical message signed by the issuer over the Pairing v2 transcript and
/// raw encrypted key bundle bytes (`rk_transfer_v2`).
pub fn build_pairing_v2_issuer_bundle_message(
    transcript: &str,
    encrypted_key_bundle_bytes: &[u8],
) -> Vec<u8> {
    let digest = Sha256::digest(encrypted_key_bundle_bytes);
    let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
    format!("{transcript}\nbundle_sha256={hex}").into_bytes()
}

/// Canonical message signed by the claimer on `POST /confirm`.
pub fn build_pairing_v2_claimer_confirm_message(transcript: &str) -> Vec<u8> {
    format!("{transcript}\nconfirm").into_bytes()
}

// ─────────────────────────────────────────────────────────────────────────────
// Stateless RFC 9421-Aligned HTTP Request Signing
// ─────────────────────────────────────────────────────────────────────────────

/// Signed HTTP proof headers attached to every trusted-device Cloud request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedRequestHeaders {
    pub content_digest: String,
    pub sig_input: String,
    pub sig: String,
}

/// Compute `x-wf-content-digest`: `sha-256=:<base64(SHA-256(body))>:`.
pub fn compute_content_digest_header(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    format!("sha-256=:{}:", BASE64.encode(digest))
}

/// Build the canonical RFC 9421-aligned HTTP signature base.
pub fn build_request_signature_base(
    method: &str,
    path: &str,
    query: &str,
    device_id: &str,
    content_digest: &str,
    signature_params: &str,
) -> Vec<u8> {
    let normalized_query = if query.is_empty() { "?" } else { query };
    format!(
        "\"@method\": {}\n\"@path\": {}\n\"@query\": {}\n\"x-wf-device-id\": {}\n\"x-wf-content-digest\": {}\n\"@signature-params\": {}",
        method.to_ascii_uppercase(),
        path,
        normalized_query,
        device_id.to_ascii_lowercase(),
        content_digest,
        signature_params,
    )
    .into_bytes()
}

/// Produce `x-wf-content-digest`, `x-wf-sig-input`, and `x-wf-sig` headers for an HTTP request
/// using explicit timestamp & nonce (useful for deterministic testing).
pub fn sign_http_request_with_params(
    keypair: &DeviceSigningKeyPair,
    method: &str,
    url: &reqwest::Url,
    device_id: &str,
    body: &[u8],
    created_unix_sec: u64,
    nonce: &str,
) -> SignedRequestHeaders {
    let content_digest = compute_content_digest_header(body);
    let keyid = keypair.key_id();
    let signature_params = format!(
        "{REQUIRED_SIG_COMPONENTS};created={created_unix_sec};keyid=\"{keyid}\";nonce=\"{nonce}\";alg=\"ed25519\""
    );
    let normalized_query = match url.query() {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => "?".to_string(),
    };
    let base = build_request_signature_base(
        method,
        url.path(),
        &normalized_query,
        device_id,
        &content_digest,
        &signature_params,
    );
    let sig_b64 = keypair.sign_b64(&base);
    SignedRequestHeaders {
        content_digest,
        sig_input: format!("sig1={signature_params}"),
        sig: format!("sig1=:{sig_b64}:"),
    }
}

/// Produce signed HTTP headers using the current wall-clock timestamp and a fresh UUID v4 nonce.
pub fn sign_http_request(
    keypair: &DeviceSigningKeyPair,
    method: &str,
    url: &reqwest::Url,
    device_id: &str,
    body: &[u8],
) -> SignedRequestHeaders {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let nonce = uuid::Uuid::new_v4().to_string();
    sign_http_request_with_params(keypair, method, url, device_id, body, created, &nonce)
}

/// Extract the RFC 9421 `@authority` value matching JS `new URL(url).host.toLowerCase()`.
/// Default scheme ports (80 for http, 443 for https) are omitted by `reqwest::Url::port()`.
pub fn url_authority(url: &reqwest::Url) -> Result<String, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "URL is missing authority host".to_string())?
        .to_ascii_lowercase();
    match url.port() {
        Some(port) => Ok(format!("{host}:{port}")),
        None => Ok(host),
    }
}

/// Format the brokerage 7-component `x-wf-sig-input` header value.
pub fn format_brokerage_sig_input_header(
    created_unix_sec: u64,
    keyid: &str,
    nonce: &str,
) -> String {
    format!(
        "sig1={BROKERAGE_REQUIRED_SIG_COMPONENTS};created={created_unix_sec};keyid=\"{keyid}\";nonce=\"{nonce}\";alg=\"ed25519\""
    )
}

/// Build the canonical 7-component RFC 9421 brokerage HTTP signature base.
/// Must match Cloud `buildBrokerageRequestSignatureBase` in `device-signing.ts` byte-for-byte.
#[allow(clippy::too_many_arguments)]
pub fn build_brokerage_request_signature_base(
    method: &str,
    authority: &str,
    path: &str,
    query: &str,
    authorization: &str,
    device_id: &str,
    content_digest: &str,
    signature_params: &str,
) -> Vec<u8> {
    let normalized_query = if query.is_empty() { "?" } else { query };
    format!(
        "\"@method\": {}\n\"@authority\": {}\n\"@path\": {}\n\"@query\": {}\n\"authorization\": {}\n\"x-wf-device-id\": {}\n\"x-wf-content-digest\": {}\n\"@signature-params\": {}",
        method.to_ascii_uppercase(),
        authority.trim().to_ascii_lowercase(),
        path,
        normalized_query,
        authorization.trim(),
        device_id.to_ascii_lowercase(),
        content_digest,
        signature_params,
    )
    .into_bytes()
}

/// Produce strict 7-component brokerage signed HTTP headers using explicit timestamp & nonce.
#[allow(clippy::too_many_arguments)]
pub fn sign_broker_http_request_with_params(
    keypair: &DeviceSigningKeyPair,
    method: &str,
    url: &reqwest::Url,
    authorization: &str,
    device_id: &str,
    body: &[u8],
    created_unix_sec: u64,
    nonce: &str,
) -> Result<SignedRequestHeaders, String> {
    let authority = url_authority(url)?;
    let content_digest = compute_content_digest_header(body);
    let keyid = keypair.key_id();
    let signature_params = format!(
        "{BROKERAGE_REQUIRED_SIG_COMPONENTS};created={created_unix_sec};keyid=\"{keyid}\";nonce=\"{nonce}\";alg=\"ed25519\""
    );
    let normalized_query = match url.query() {
        Some(q) if !q.is_empty() => format!("?{q}"),
        _ => "?".to_string(),
    };
    let base = build_brokerage_request_signature_base(
        method,
        &authority,
        url.path(),
        &normalized_query,
        authorization,
        device_id,
        &content_digest,
        &signature_params,
    );
    let sig_b64 = keypair.sign_b64(&base);
    Ok(SignedRequestHeaders {
        content_digest,
        sig_input: format!("sig1={signature_params}"),
        sig: format!("sig1=:{sig_b64}:"),
    })
}

/// Produce strict 7-component brokerage signed HTTP headers using the current wall-clock
/// timestamp and a fresh UUID v4 single-use nonce.
pub fn sign_broker_http_request(
    keypair: &DeviceSigningKeyPair,
    method: &str,
    url: &reqwest::Url,
    authorization: &str,
    device_id: &str,
    body: &[u8],
) -> Result<SignedRequestHeaders, String> {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let nonce = uuid::Uuid::new_v4().to_string();
    sign_broker_http_request_with_params(
        keypair,
        method,
        url,
        authorization,
        device_id,
        body,
        created,
        &nonce,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemorySecretStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MemorySecretStore {
        fn set_secret(&self, service: &str, secret: &str) -> wealthfolio_core::errors::Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(service.to_string(), secret.to_string());
            Ok(())
        }
        fn get_secret(&self, service: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(service).cloned())
        }
        fn delete_secret(&self, service: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().remove(service);
            Ok(())
        }
    }

    #[test]
    fn signing_key_wipes_on_drop() {
        fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>() {}
        wipes_on_drop::<SigningKey>();
    }

    #[test]
    fn debug_output_redacts_secret_seed() {
        let kp = DeviceSigningKeyPair::generate();
        let debug = format!("{kp:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains(kp.seed_b64().as_str()));
    }

    #[test]
    fn cross_language_golden_vector_matches_cloud() {
        // Seeds 0x00..0x1f (issuer) and 0x20..0x3f (claimer) — must match Cloud
        // `apps/api/src/device-sync/device-signing.test.ts` byte-for-byte across
        // pubkeys, keyid, and all four canonical payload signatures.
        let mut seed = [0u8; 32];
        let mut claimer_seed = [0u8; 32];
        for i in 0..32 {
            seed[i] = i as u8;
            claimer_seed[i] = (0x20 + i) as u8;
        }
        let kp = DeviceSigningKeyPair::from_seed_bytes(&seed);
        let claimer_kp = DeviceSigningKeyPair::from_seed_bytes(&claimer_seed);

        assert_eq!(
            kp.public_key_b64(),
            "A6EHv/POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg="
        );
        assert_eq!(
            claimer_kp.public_key_b64(),
            "Kay64UG8yvCyLhqU000LxzYeUm0L/hLIl5S8kyKWbdc="
        );
        assert_eq!(kp.key_id(), "Vkdap1RjR0wChd9dvyvKtw");
        assert_eq!(
            derive_signing_key_id(&kp.public_key_b64()).unwrap(),
            "Vkdap1RjR0wChd9dvyvKtw"
        );

        // 1. Device bind message
        let bind_msg = build_device_bind_message(&DeviceBindParams {
            purpose: DeviceBindPurpose::Bootstrap,
            team_id: "11111111-1111-7111-8111-111111111111",
            user_id: "22222222-2222-7222-8222-222222222222",
            device_id: "33333333-3333-7333-8333-333333333333",
            key_version: 1,
            challenge: "chal-1",
            nonce: "nonce-1",
            signing_public_key: &kp.public_key_b64(),
        });
        assert_eq!(
            kp.sign_b64(&bind_msg),
            "yorgvE6GDWlM3j2um8cLldyGye34VupW8mwI4L5iZ87wDeXL2rKcMY3RSGlTEE8xTH9DUPoE7OEIhm8/jjt/DA=="
        );

        // 2 & 3. Pairing v2 transcript issuer bundle + claimer confirm
        let issuer_eph_pub = BASE64.encode([1u8; 32]);
        let claimer_eph_pub = BASE64.encode([2u8; 32]);
        let transcript = build_pairing_v2_transcript(&PairingV2TranscriptParams {
            session_id: "019b606a-e90b-76a3-94ef-f719b67faa01",
            key_version: 2,
            issuer_device_id: "019b606a-e90b-76a3-94ef-f719b67faa02",
            claimer_device_id: "019b606a-e90b-76a3-94ef-f719b67faa03",
            issuer_eph_pub: &issuer_eph_pub,
            claimer_eph_pub: &claimer_eph_pub,
            issuer_signing_pub: &kp.public_key_b64(),
            claimer_signing_pub: &claimer_kp.public_key_b64(),
        });
        let issuer_bundle_msg =
            build_pairing_v2_issuer_bundle_message(&transcript, &[1, 2, 3, 4, 5]);
        assert_eq!(
            kp.sign_b64(&issuer_bundle_msg),
            "TryJIrigNJzE/W+xjhOzhMHCDP9e3KaSgVPYpiWH3RkU/aL0RXOEj2t69Yod8t59k0jiRL6teRe9zZGwN1o4CQ=="
        );
        let claimer_confirm_msg = build_pairing_v2_claimer_confirm_message(&transcript);
        assert_eq!(
            claimer_kp.sign_b64(&claimer_confirm_msg),
            "ivf3aig6dUU6Xk7wa9zmwleSU4DiIkXpKYtJ53sfHGuoznYquq4gVOryomH1e6k/M2k9IGilGPMGnZhPZV1zBA=="
        );

        // 4. HTTP request signature
        let url = reqwest::Url::parse(
            "https://api.wealthfolio.app/api/v1/sync/events/manifest?since=10&limit=200",
        )
        .unwrap();
        let headers = sign_http_request_with_params(
            &kp,
            "POST",
            &url,
            "019b606a-e90b-76a3-94ef-f719b67faa90",
            br#"{"applied_seq":10}"#,
            1_797_000_000,
            "019b606a-e90b-76a3-94ef-f719b67faa91",
        );
        assert_eq!(
            headers.content_digest,
            "sha-256=:VRyRG6+lUy7Oq0/X6nGOI+whmgWdB4vsGqWcZ0SWulg=:"
        );
        assert_eq!(
            headers.sig_input,
            r#"sig1=("@method" "@path" "@query" "x-wf-device-id" "x-wf-content-digest");created=1797000000;keyid="Vkdap1RjR0wChd9dvyvKtw";nonce="019b606a-e90b-76a3-94ef-f719b67faa91";alg="ed25519""#
        );
        assert_eq!(
            headers.sig,
            "sig1=:wZstGjes1468I8stMMn2Z0x91OKxwDhNnzUcONx5xjU0giANMiMOk9B7tHO+cHBzmP39Z3V1Lu5dLAFkcp9PCw==:"
        );
    }

    #[test]
    fn http_request_signature_verifies_and_rejects_tampering() {
        let kp = DeviceSigningKeyPair::generate();
        let url = reqwest::Url::parse(
            "https://api.wealthfolio.app/api/v1/sync/events/manifest?since=42&limit=500",
        )
        .unwrap();
        let device_id = "11111111-1111-4111-8111-111111111111";
        let body = b"";
        let headers = sign_http_request_with_params(
            &kp,
            "GET",
            &url,
            device_id,
            body,
            1_750_000_000,
            "nonce-12345678",
        );

        assert_eq!(
            headers.content_digest,
            "sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:"
        );
        assert!(headers.sig_input.starts_with("sig1=("));
        assert!(headers.sig.starts_with("sig1=:"));
        assert!(headers.sig.ends_with(':'));

        let sig_params = headers.sig_input.strip_prefix("sig1=").unwrap();
        let sig_b64 = headers
            .sig
            .strip_prefix("sig1=:")
            .unwrap()
            .strip_suffix(':')
            .unwrap();
        let base = build_request_signature_base(
            "GET",
            "/api/v1/sync/events/manifest",
            "?since=42&limit=500",
            device_id,
            &headers.content_digest,
            sig_params,
        );
        verify_ed25519_signature(&kp.public_key_b64(), &base, sig_b64).unwrap();

        // Mutated query must fail verification.
        let tampered_base = build_request_signature_base(
            "GET",
            "/api/v1/sync/events/manifest",
            "?since=99&limit=500",
            device_id,
            &headers.content_digest,
            sig_params,
        );
        assert!(verify_ed25519_signature(&kp.public_key_b64(), &tampered_base, sig_b64).is_err());
    }

    #[test]
    fn http_request_signature_normalizes_empty_query_to_question_mark() {
        let kp = DeviceSigningKeyPair::generate();
        let url =
            reqwest::Url::parse("https://api.wealthfolio.app/api/v1/sync/events/ack").unwrap();
        let body = br#"{"applied_seq":10}"#;
        let headers = sign_http_request_with_params(
            &kp,
            "POST",
            &url,
            "11111111-1111-4111-8111-111111111111",
            body,
            1_750_000_000,
            "nonce-12345678",
        );
        let sig_params = headers.sig_input.strip_prefix("sig1=").unwrap();
        let sig_b64 = headers
            .sig
            .strip_prefix("sig1=:")
            .unwrap()
            .strip_suffix(':')
            .unwrap();
        let base = build_request_signature_base(
            "POST",
            "/api/v1/sync/events/ack",
            "?",
            "11111111-1111-4111-8111-111111111111",
            &headers.content_digest,
            sig_params,
        );
        verify_ed25519_signature(&kp.public_key_b64(), &base, sig_b64).unwrap();
    }

    #[test]
    fn secret_store_lifecycle_persists_reloads_and_clears() {
        let store = MemorySecretStore::default();
        assert!(load_device_signing_key(&store).unwrap().is_none());

        let created = load_or_create_device_signing_key(&store).unwrap();
        let reloaded = load_or_create_device_signing_key(&store).unwrap();
        assert_eq!(created.public_key_b64(), reloaded.public_key_b64());
        assert_eq!(created.key_id(), reloaded.key_id());

        clear_device_signing_key(&store).unwrap();
        assert!(load_device_signing_key(&store).unwrap().is_none());
    }

    #[test]
    fn canonical_bind_and_pairing_v2_payloads_verify() {
        let kp = DeviceSigningKeyPair::generate();
        let bind_msg = build_device_bind_message(&DeviceBindParams {
            purpose: DeviceBindPurpose::Bootstrap,
            team_id: "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
            user_id: "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB",
            device_id: "CCCCCCCC-CCCC-4CCC-8CCC-CCCCCCCCCCCC",
            key_version: 1,
            challenge: "chal-1",
            nonce: "nonce-1",
            signing_public_key: &kp.public_key_b64(),
        });
        let bind_text = String::from_utf8(bind_msg.clone()).unwrap();
        assert!(bind_text.contains("team_id=aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"));
        let sig = kp.sign_b64(&bind_msg);
        verify_ed25519_signature(&kp.public_key_b64(), &bind_msg, &sig).unwrap();

        let transcript = build_pairing_v2_transcript(&PairingV2TranscriptParams {
            session_id: "DDDDDDDD-DDDD-4DDD-8DDD-DDDDDDDDDDDD",
            key_version: 2,
            issuer_device_id: "11111111-1111-4111-8111-111111111111",
            claimer_device_id: "22222222-2222-4222-8222-222222222222",
            issuer_eph_pub: "issuer-eph",
            claimer_eph_pub: "claimer-eph",
            issuer_signing_pub: &kp.public_key_b64(),
            claimer_signing_pub: &kp.public_key_b64(),
        });
        let issuer_msg = build_pairing_v2_issuer_bundle_message(&transcript, b"ciphertext");
        let issuer_sig = kp.sign_b64(&issuer_msg);
        verify_ed25519_signature(&kp.public_key_b64(), &issuer_msg, &issuer_sig).unwrap();

        let confirm_msg = build_pairing_v2_claimer_confirm_message(&transcript);
        let confirm_sig = kp.sign_b64(&confirm_msg);
        verify_ed25519_signature(&kp.public_key_b64(), &confirm_msg, &confirm_sig).unwrap();
    }

    #[test]
    fn brokerage_7_component_golden_vector_matches_cloud_byte_for_byte() {
        // Must match Cloud `apps/api/src/device-sync/device-signing.brokerage.test.ts` byte-for-byte.
        let body = br#"{"broker_unlock_key":"AAAA"}"#;
        let content_digest = compute_content_digest_header(body);
        let sig_input = format_brokerage_sig_input_header(
            1_767_000_000,
            "abcdefghijklmnopqrstuv",
            "nonce_12345678",
        );
        let sig_params = sig_input.strip_prefix("sig1=").unwrap();

        let base_bytes = build_brokerage_request_signature_base(
            "post",
            "API.Wealthfolio.App:443",
            "/api/v1/brokerage/connections",
            "",
            "Bearer jwt_token_sample",
            "019B606A-E90B-76A3-94EF-F719B67FAA90",
            &content_digest,
            sig_params,
        );
        let base_text = String::from_utf8(base_bytes).unwrap();
        let expected = [
            "\"@method\": POST".to_string(),
            "\"@authority\": api.wealthfolio.app:443".to_string(),
            "\"@path\": /api/v1/brokerage/connections".to_string(),
            "\"@query\": ?".to_string(),
            "\"authorization\": Bearer jwt_token_sample".to_string(),
            "\"x-wf-device-id\": 019b606a-e90b-76a3-94ef-f719b67faa90".to_string(),
            format!("\"x-wf-content-digest\": {content_digest}"),
            format!(
                "\"@signature-params\": {BROKERAGE_REQUIRED_SIG_COMPONENTS};created=1767000000;keyid=\"abcdefghijklmnopqrstuv\";nonce=\"nonce_12345678\";alg=\"ed25519\""
            ),
        ]
        .join("\n");
        assert_eq!(base_text, expected);
    }

    #[test]
    fn brokerage_signed_request_binds_authority_authorization_and_rejects_tampering() {
        let mut seed = [0u8; 32];
        for (i, byte) in seed.iter_mut().enumerate() {
            *byte = i as u8;
        }
        let kp = DeviceSigningKeyPair::from_seed_bytes(&seed);
        let url = reqwest::Url::parse("https://api.wealthfolio.app/api/v1/brokerage/connections")
            .unwrap();
        let body = br#"{"broker_unlock_key":"AAAA"}"#;
        let device_id = "019b606a-e90b-76a3-94ef-f719b67faa90";
        let auth = "Bearer jwt_token_sample";

        let headers = sign_broker_http_request_with_params(
            &kp,
            "POST",
            &url,
            auth,
            device_id,
            body,
            1_767_000_000,
            "nonce_12345678",
        )
        .unwrap();

        assert_eq!(
            headers.sig_input,
            format!(
                "sig1={BROKERAGE_REQUIRED_SIG_COMPONENTS};created=1767000000;keyid=\"{}\";nonce=\"nonce_12345678\";alg=\"ed25519\"",
                kp.key_id()
            )
        );

        let sig_params = headers.sig_input.strip_prefix("sig1=").unwrap();
        let sig_b64 = headers
            .sig
            .strip_prefix("sig1=:")
            .unwrap()
            .strip_suffix(':')
            .unwrap();

        let valid_base = build_brokerage_request_signature_base(
            "POST",
            "api.wealthfolio.app",
            "/api/v1/brokerage/connections",
            "?",
            auth,
            device_id,
            &headers.content_digest,
            sig_params,
        );
        verify_ed25519_signature(&kp.public_key_b64(), &valid_base, sig_b64).unwrap();

        // Cross-origin authority tampering must fail verification.
        let wrong_authority_base = build_brokerage_request_signature_base(
            "POST",
            "evil.example.com",
            "/api/v1/brokerage/connections",
            "?",
            auth,
            device_id,
            &headers.content_digest,
            sig_params,
        );
        assert!(
            verify_ed25519_signature(&kp.public_key_b64(), &wrong_authority_base, sig_b64).is_err()
        );

        // Swapped bearer token must fail verification.
        let wrong_auth_base = build_brokerage_request_signature_base(
            "POST",
            "api.wealthfolio.app",
            "/api/v1/brokerage/connections",
            "?",
            "Bearer other_jwt_token",
            device_id,
            &headers.content_digest,
            sig_params,
        );
        assert!(verify_ed25519_signature(&kp.public_key_b64(), &wrong_auth_base, sig_b64).is_err());

        // Explicit non-default port is preserved in `@authority`, default port omitted.
        let non_default_port =
            reqwest::Url::parse("http://127.0.0.1:8787/api/v1/brokerage/connections").unwrap();
        assert_eq!(url_authority(&non_default_port).unwrap(), "127.0.0.1:8787");
        let default_port =
            reqwest::Url::parse("https://API.Wealthfolio.App:443/api/v1/brokerage/connections")
                .unwrap();
        assert_eq!(url_authority(&default_port).unwrap(), "api.wealthfolio.app");
    }
}
