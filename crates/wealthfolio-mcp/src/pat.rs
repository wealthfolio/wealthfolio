//! Shared Personal Access Token (PAT) helpers for MCP transport auth.
//!
//! Both runtime hosts (the Axum web server and the embedded Tauri server)
//! mint and validate the same token format:
//!
//! `wfp_` + 43-char base64url (no padding) of 32 OS-random bytes. Lookup
//! uses the first 12 chars after the prefix; verification is a
//! constant-time comparison of the SHA-256 hex of the full presented
//! string against stored hashes. Raw tokens are never stored or logged.
//!
//! This module owns generation/prefix/hash plus the [`authenticate`]
//! routine that turns a presented bearer string into the authenticated
//! token's scopes + fingerprint. Hosts wrap this in their own HTTP
//! middleware (throttling `last_used_at`, injecting an auth context, etc.).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use rand::Rng;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use wealthfolio_storage_sqlite::agent::PatRepository;

/// Bearer token prefix for personal access tokens.
pub const PAT_PREFIX: &str = "wfp_";
/// Length of the lookup prefix stored alongside the hash (chars after `wfp_`).
pub const TOKEN_PREFIX_LEN: usize = 12;

/// Generates a fresh PAT: `wfp_` + 43-char base64url of 32 OS RNG bytes.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    UnwrapErr(SysRng).fill_bytes(&mut bytes);
    format!("{PAT_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// Lookup prefix: the first 12 chars after `wfp_`. `None` when the token
/// does not look like a PAT.
pub fn token_prefix(token: &str) -> Option<&str> {
    let rest = token.strip_prefix(PAT_PREFIX)?;
    rest.get(..TOKEN_PREFIX_LEN)
}

/// SHA-256 hex of the full presented token string.
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// A presented PAT that matched a stored, unrevoked, unexpired row.
#[derive(Debug, Clone)]
pub struct AuthenticatedPat {
    /// Row id of the matched token.
    pub id: String,
    /// Canonical scope strings persisted with the token.
    pub scopes: Vec<String>,
    /// `sha256:<hex-prefix>` of the presented credential — never the raw token.
    pub fingerprint: String,
}

/// Validates a presented bearer string against the PAT store.
///
/// Returns `Some(AuthenticatedPat)` only when the token matches a stored
/// hash (constant-time) and is neither revoked nor expired. A malformed
/// prefix, no match, or a revoked, expired or unparseable expiry returns
/// `None`. A failed lookup is an error, so the host can say the server could
/// not check the token rather than that the token is wrong; it never grants
/// access.
///
/// `last_used_at` is updated best-effort and never blocks or affects the
/// result; hosts that want throttling should handle it themselves.
pub async fn authenticate(
    repo: &PatRepository,
    presented: &str,
) -> wealthfolio_core::Result<Option<AuthenticatedPat>> {
    let Some(prefix) = token_prefix(presented) else {
        return Ok(None);
    };
    let presented_hash = hash_token(presented);
    let candidates = repo.find_by_prefix(prefix)?;

    let now = chrono::Utc::now();
    let Some(matched) = candidates.into_iter().find(|candidate| {
        let stored = candidate.token_hash.as_bytes();
        let received = presented_hash.as_bytes();
        received.len() == stored.len() && bool::from(received.ct_eq(stored))
    }) else {
        return Ok(None);
    };

    if matched.revoked_at.is_some() {
        return Ok(None);
    }
    if let Some(expires_at) = &matched.expires_at {
        // Unparseable expiry fails closed.
        match chrono::DateTime::parse_from_rfc3339(expires_at) {
            Ok(expiry) if expiry >= now => {}
            _ => return Ok(None),
        }
    }

    // Best-effort; failures are logged, not surfaced.
    if let Err(err) = repo.touch_last_used(&matched.id).await {
        log::warn!("Failed to update PAT last_used_at: {err}");
    }

    let scopes: Vec<String> = serde_json::from_str(&matched.scopes_json).unwrap_or_default();
    Ok(Some(AuthenticatedPat {
        id: matched.id,
        scopes,
        fingerprint: format!("sha256:{}", &presented_hash[..16]),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_token_hash_and_fingerprint() {
        // Stored token hashes must keep matching after a sha2 upgrade. Synthetic token;
        // never regenerate these values to make an upgrade pass.
        let token = "wfp_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        assert_eq!(token_prefix(token), Some("AAECAwQFBgcI"));
        let hash = "9309065465d70c06db77b4db692a67fa79c5c3b2497da20794aa0e55d67a4bd7";
        assert_eq!(hash_token(token), hash);
        assert_eq!(crate::token_fingerprint(token), format!("sha256:{hash}"));
    }
}
