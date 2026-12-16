//! Sync event payload envelopes (`v1` legacy and `wf-ev2:` authenticated).
//!
//! `v1` payloads are raw base64 (`nonce_24 || XChaCha20Poly1305(plaintext)` with empty AAD).
//! `wf-ev2:` payloads bind all client-authored event metadata as length-prefixed canonical
//! Additional Authenticated Data (AAD) under the prefix `wf-ev2:<base64(...)>`.
//!
//! Because neither `-` nor `:` is part of the standard base64 alphabet, versioned prefixes
//! cannot collide with legacy `v1` ciphertexts. Unknown versioned prefixes (`wf-ev*`) and
//! malformed `wf-ev2:` payloads fail closed and never fall back to `v1`.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use zeroize::Zeroizing;

use crate::crypto;
use crate::SyncEvent;

/// Wire prefix for authenticated v2 event envelopes.
pub const EVENT_ENVELOPE_V2_PREFIX: &str = "wf-ev2:";

/// Error string returned when an event carries a newer versioned envelope prefix (`wf-ev3:`, etc.).
pub const UNSUPPORTED_EVENT_ENVELOPE_VERSION: &str = "Unsupported event envelope version";

/// Prefix shared by versioned event envelopes (`wf-ev<N>:`).
const EVENT_ENVELOPE_VERSIONED_PREFIX: &str = "wf-ev";

/// Domain-separation magic bytes for `wf-ev2:` canonical AAD.
const EVENT_ENVELOPE_V2_AAD_DOMAIN: &[u8] = b"wf-ev2";

/// Client-authored event metadata bound as Additional Authenticated Data in `wf-ev2:`.
///
/// Server-assigned fields (`seq`, `server_timestamp`, `user_id`, `team_id`) are excluded
/// because the writer does not know them when sealing the payload; team/vault isolation is
/// cryptographically enforced by the per-team `root_key`.
///
/// Wire convention: `event_id` and `device_id` are canonical lowercase hyphenated UUIDs
/// (matching Rust `Uuid::to_string()` and PostgreSQL `uuid` serialization on Cloud).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventEnvelopeAad<'a> {
    pub event_id: &'a str,
    pub device_id: &'a str,
    pub event_type: &'a str,
    pub entity: &'a str,
    pub entity_id: &'a str,
    pub client_timestamp: &'a str,
    pub payload_key_version: i32,
}

/// Decrypted event payload along with the canonical UTC millisecond `client_timestamp`
/// authenticated in `wf-ev2:` AAD (`None` for legacy `v1` payloads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecryptedEventPayload {
    pub plaintext: String,
    pub authenticated_client_timestamp: Option<String>,
}

impl<'a> EventEnvelopeAad<'a> {
    /// Build AAD fields directly from a pulled `SyncEvent`.
    pub fn from_sync_event(event: &'a SyncEvent) -> Self {
        Self {
            event_id: &event.event_id,
            device_id: &event.device_id,
            event_type: &event.event_type,
            entity: &event.entity,
            entity_id: &event.entity_id,
            client_timestamp: &event.client_timestamp,
            payload_key_version: event.payload_key_version,
        }
    }
}

/// Validate and encode `EventEnvelopeAad` into unambiguous canonical bytes for `wf-ev2:`.
///
/// Format (all integers unsigned big-endian, all strings UTF-8):
/// - `b"wf-ev2"` (6 bytes)
/// - `payload_key_version` (`u32`, strictly `>= 1`)
/// - For each field in `[event_id, device_id, event_type, entity, entity_id, canonical_client_timestamp]`:
///   `u32(byte_len) || utf8_bytes`
///
/// `client_timestamp` is normalized to UTC millisecond RFC 3339 (`YYYY-MM-DDTHH:mm:ss.sssZ`),
/// matching Cloud's `new Date(client_timestamp).toISOString()` wire normalization.
pub fn encode_event_envelope_v2_aad(aad: &EventEnvelopeAad<'_>) -> Result<Vec<u8>, String> {
    encode_event_envelope_v2_aad_with_timestamp(aad).map(|(encoded, _)| encoded)
}

fn encode_event_envelope_v2_aad_with_timestamp(
    aad: &EventEnvelopeAad<'_>,
) -> Result<(Vec<u8>, String), String> {
    let key_version = validate_v2_key_version(aad.payload_key_version)?;
    let canonical_timestamp = crate::normalize_sync_datetime(aad.client_timestamp)
        .map_err(|_| "Invalid event client_timestamp for wf-ev2 AAD".to_string())?;

    let fields = [
        aad.event_id,
        aad.device_id,
        aad.event_type,
        aad.entity,
        aad.entity_id,
        canonical_timestamp.as_str(),
    ];

    let total_len = EVENT_ENVELOPE_V2_AAD_DOMAIN.len()
        + std::mem::size_of::<u32>()
        + fields
            .iter()
            .map(|field| std::mem::size_of::<u32>() + field.len())
            .sum::<usize>();
    let mut encoded = Vec::with_capacity(total_len);
    encoded.extend_from_slice(EVENT_ENVELOPE_V2_AAD_DOMAIN);
    encoded.extend_from_slice(&key_version.to_be_bytes());
    for field in fields {
        let len = u32::try_from(field.len())
            .map_err(|_| "Event envelope AAD field exceeds maximum length".to_string())?;
        encoded.extend_from_slice(&len.to_be_bytes());
        encoded.extend_from_slice(field.as_bytes());
    }

    Ok((encoded, canonical_timestamp))
}

fn validate_v2_key_version(payload_key_version: i32) -> Result<u32, String> {
    u32::try_from(payload_key_version)
        .ok()
        .filter(|&version| version >= 1)
        .ok_or_else(|| {
            format!(
                "Invalid payload_key_version {} for wf-ev2 envelope: must be >= 1",
                payload_key_version
            )
        })
}

/// Seal a payload using legacy unprefixed `v1` format (empty AAD).
pub fn encrypt_event_payload_v1(
    root_key_b64: &str,
    payload_key_version: i32,
    plaintext_payload: &str,
) -> Result<String, String> {
    let key_version = payload_key_version.max(1) as u32;
    let dek = Zeroizing::new(
        crypto::derive_dek(root_key_b64, key_version)
            .map_err(|e| format!("Failed to derive event DEK: {e}"))?,
    );
    crypto::encrypt(&dek, plaintext_payload)
        .map_err(|e| format!("Failed to encrypt sync payload: {e}"))
}

/// Seal a payload using authenticated `wf-ev2:` format binding all `aad` metadata.
pub fn encrypt_event_payload_v2(
    root_key_b64: &str,
    aad: &EventEnvelopeAad<'_>,
    plaintext_payload: &str,
) -> Result<String, String> {
    let key_version = validate_v2_key_version(aad.payload_key_version)?;
    let aad_bytes = encode_event_envelope_v2_aad(aad)?;
    let dek = Zeroizing::new(
        crypto::derive_dek(root_key_b64, key_version)
            .map_err(|e| format!("Failed to derive event DEK: {e}"))?,
    );
    let encrypted = crypto::encrypt_bytes_with_aad(&dek, plaintext_payload.as_bytes(), &aad_bytes)
        .map_err(|e| format!("Failed to encrypt wf-ev2 sync payload: {e}"))?;
    Ok(format!(
        "{EVENT_ENVELOPE_V2_PREFIX}{}",
        BASE64.encode(encrypted)
    ))
}

/// Decrypt an event payload, supporting both `wf-ev2:` (authenticated metadata) and legacy `v1`.
///
/// Returns the decrypted plaintext plus, for `wf-ev2:`, the exact canonical UTC millisecond
/// `client_timestamp` authenticated in the AAD so downstream replay/LWW never observes a
/// non-canonical timestamp format.
///
/// Malformed `wf-ev2:` payloads and unknown versioned envelopes (`wf-ev*`) fail closed
/// without falling back to `v1`.
pub fn decrypt_event_payload_verified(
    root_key_b64: &str,
    aad: &EventEnvelopeAad<'_>,
    encrypted_payload: &str,
) -> Result<DecryptedEventPayload, String> {
    if let Some(encoded) = encrypted_payload.strip_prefix(EVENT_ENVELOPE_V2_PREFIX) {
        let key_version = validate_v2_key_version(aad.payload_key_version)?;
        let (aad_bytes, canonical_timestamp) = encode_event_envelope_v2_aad_with_timestamp(aad)?;
        let data = BASE64
            .decode(encoded)
            .map_err(|e| format!("Invalid wf-ev2 ciphertext: {e}"))?;
        let dek = Zeroizing::new(
            crypto::derive_dek(root_key_b64, key_version)
                .map_err(|e| format!("Failed to derive event DEK: {e}"))?,
        );
        let plaintext = crypto::decrypt_bytes_with_aad(&dek, &data, &aad_bytes)
            .map_err(|e| format!("Failed to authenticate wf-ev2 sync payload: {e}"))?;
        let plaintext = String::from_utf8(plaintext)
            .map_err(|e| format!("Invalid UTF-8 in wf-ev2 plaintext: {e}"))?;
        return Ok(DecryptedEventPayload {
            plaintext,
            authenticated_client_timestamp: Some(canonical_timestamp),
        });
    }

    if encrypted_payload.starts_with(EVENT_ENVELOPE_VERSIONED_PREFIX) {
        return Err(UNSUPPORTED_EVENT_ENVELOPE_VERSION.to_string());
    }

    let key_version = aad.payload_key_version.max(1) as u32;
    let dek = Zeroizing::new(
        crypto::derive_dek(root_key_b64, key_version)
            .map_err(|e| format!("Failed to derive event DEK: {e}"))?,
    );
    let plaintext = crypto::decrypt(&dek, encrypted_payload)
        .map_err(|e| format!("Failed to decrypt sync payload: {e}"))?;
    Ok(DecryptedEventPayload {
        plaintext,
        authenticated_client_timestamp: None,
    })
}

/// Decrypt an event payload and return only the plaintext string.
pub fn decrypt_event_payload(
    root_key_b64: &str,
    aad: &EventEnvelopeAad<'_>,
    encrypted_payload: &str,
) -> Result<String, String> {
    decrypt_event_payload_verified(root_key_b64, aad, encrypted_payload)
        .map(|decrypted| decrypted.plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN_ROOT_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    const GOLDEN_NONCE: [u8; 24] = [
        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e,
        0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27,
    ];

    fn sample_aad() -> EventEnvelopeAad<'static> {
        EventEnvelopeAad {
            event_id: "019b606a-e90b-76a3-94ef-f719b67faa90",
            device_id: "019b606a-e90b-76a3-94ef-f719b67faa91",
            event_type: "account.update.v8",
            entity: "account",
            entity_id: "019b606a-e90b-76a3-94ef-f719b67faa92",
            client_timestamp: "2026-04-29T12:00:00.123Z",
            payload_key_version: 1,
        }
    }

    fn encrypt_v2_deterministic(
        root_key_b64: &str,
        nonce: [u8; 24],
        aad: &EventEnvelopeAad<'_>,
        plaintext: &str,
    ) -> String {
        let key_version = validate_v2_key_version(aad.payload_key_version).unwrap();
        let aad_bytes = encode_event_envelope_v2_aad(aad).unwrap();
        let dek = crypto::derive_dek(root_key_b64, key_version).unwrap();
        let bytes =
            crypto::encrypt_bytes_with_nonce_and_aad(&dek, nonce, plaintext.as_bytes(), &aad_bytes)
                .unwrap();
        format!("{EVENT_ENVELOPE_V2_PREFIX}{}", BASE64.encode(bytes))
    }

    #[test]
    fn wf_ev2_roundtrip_and_v1_dual_read() {
        let root_key = crypto::generate_root_key();
        let aad = sample_aad();
        let plaintext = r#"{"id":"019b606a-e90b-76a3-94ef-f719b67faa92","name":"Checking"}"#;

        let v2_payload = encrypt_event_payload_v2(&root_key, &aad, plaintext).unwrap();
        assert!(v2_payload.starts_with(EVENT_ENVELOPE_V2_PREFIX));
        assert_eq!(
            decrypt_event_payload(&root_key, &aad, &v2_payload).unwrap(),
            plaintext
        );

        let v1_payload = encrypt_event_payload_v1(&root_key, 1, plaintext).unwrap();
        assert!(!v1_payload.starts_with(EVENT_ENVELOPE_VERSIONED_PREFIX));
        assert_eq!(
            decrypt_event_payload(&root_key, &aad, &v1_payload).unwrap(),
            plaintext
        );
    }

    #[test]
    fn canonical_timestamp_matches_cloud_iso_string_normalization() {
        let root_key = crypto::generate_root_key();
        let plaintext = r#"{"ok":true}"#;

        // Producer writes Rust `Utc::now().to_rfc3339()` (nanoseconds + `+00:00`),
        // Cloud normalizes via JS `new Date(...).toISOString()` (`...sssZ`).
        let mut producer_aad = sample_aad();
        producer_aad.client_timestamp = "2026-04-29T12:00:00.123999999+00:00";

        let sealed = encrypt_event_payload_v2(&root_key, &producer_aad, plaintext).unwrap();

        for equivalent_ts in [
            "2026-04-29T12:00:00.123Z",
            "2026-04-29T14:00:00.123+02:00",
            "2026-04-29T14:00:00.123456+02:00",
            "2026-04-29 12:00:00.123789+00",
            "2026-04-29 12:00:00.123000+0000",
        ] {
            let mut consumer_aad = sample_aad();
            consumer_aad.client_timestamp = equivalent_ts;
            assert_eq!(
                decrypt_event_payload(&root_key, &consumer_aad, &sealed).unwrap(),
                plaintext,
                "timestamp {equivalent_ts} should canonicalize identically"
            );
        }

        // Exact-second timestamps with and without `.000` must also match.
        let mut sec_producer = sample_aad();
        sec_producer.client_timestamp = "2026-04-29T12:00:00Z";
        let sec_sealed = encrypt_event_payload_v2(&root_key, &sec_producer, plaintext).unwrap();
        let mut sec_consumer = sample_aad();
        sec_consumer.client_timestamp = "2026-04-29T12:00:00.000Z";
        assert_eq!(
            decrypt_event_payload(&root_key, &sec_consumer, &sec_sealed).unwrap(),
            plaintext
        );

        // A 1ms difference must fail authentication.
        let mut drifted = sample_aad();
        drifted.client_timestamp = "2026-04-29T12:00:00.124Z";
        assert!(decrypt_event_payload(&root_key, &drifted, &sealed).is_err());
    }

    #[test]
    fn aad_encoding_is_unambiguous_against_delimiter_collisions() {
        let aad_a = EventEnvelopeAad {
            event_id: "a:b",
            device_id: "c",
            event_type: "account.update.v8",
            entity: "account",
            entity_id: "x",
            client_timestamp: "2026-04-29T12:00:00.000Z",
            payload_key_version: 1,
        };
        let aad_b = EventEnvelopeAad {
            event_id: "a",
            device_id: "b:c",
            ..aad_a
        };

        assert_ne!(
            encode_event_envelope_v2_aad(&aad_a).unwrap(),
            encode_event_envelope_v2_aad(&aad_b).unwrap()
        );
    }

    #[test]
    fn tampering_any_aad_field_rejects_wf_ev2_payload() {
        let root_key = crypto::generate_root_key();
        let aad = sample_aad();
        let plaintext = r#"{"amount":100}"#;
        let sealed = encrypt_event_payload_v2(&root_key, &aad, plaintext).unwrap();

        let tampered_cases = [
            (
                "event_id",
                EventEnvelopeAad {
                    event_id: "019b606a-e90b-76a3-94ef-f719b67faa99",
                    ..aad
                },
            ),
            (
                "device_id",
                EventEnvelopeAad {
                    device_id: "019b606a-e90b-76a3-94ef-f719b67faa99",
                    ..aad
                },
            ),
            (
                "event_type_op",
                EventEnvelopeAad {
                    event_type: "account.delete.v8",
                    ..aad
                },
            ),
            (
                "event_type_version",
                EventEnvelopeAad {
                    event_type: "account.update.v7",
                    ..aad
                },
            ),
            (
                "entity",
                EventEnvelopeAad {
                    entity: "activity",
                    ..aad
                },
            ),
            (
                "entity_unknown",
                EventEnvelopeAad {
                    entity: "future_entity",
                    ..aad
                },
            ),
            (
                "entity_id",
                EventEnvelopeAad {
                    entity_id: "019b606a-e90b-76a3-94ef-f719b67faa99",
                    ..aad
                },
            ),
            (
                "client_timestamp",
                EventEnvelopeAad {
                    client_timestamp: "2026-04-29T12:00:01.123Z",
                    ..aad
                },
            ),
            (
                "payload_key_version_higher",
                EventEnvelopeAad {
                    payload_key_version: 2,
                    ..aad
                },
            ),
            (
                "payload_key_version_zero",
                EventEnvelopeAad {
                    payload_key_version: 0,
                    ..aad
                },
            ),
            (
                "payload_key_version_negative",
                EventEnvelopeAad {
                    payload_key_version: -1,
                    ..aad
                },
            ),
        ];

        for (name, tampered_aad) in tampered_cases {
            assert!(
                decrypt_event_payload(&root_key, &tampered_aad, &sealed).is_err(),
                "tampering {name} must fail authentication"
            );
        }
    }

    #[test]
    fn wf_ev2_never_falls_back_to_v1_and_rejects_downgrade_or_unknown_versions() {
        let root_key = crypto::generate_root_key();
        let aad = sample_aad();
        let plaintext = r#"{"secret":"value"}"#;

        // 1. Wrapping a valid v1 ciphertext with the `wf-ev2:` prefix must fail (wrong AAD).
        let v1_payload = encrypt_event_payload_v1(&root_key, 1, plaintext).unwrap();
        let prefixed_v1 = format!("{EVENT_ENVELOPE_V2_PREFIX}{v1_payload}");
        assert!(decrypt_event_payload(&root_key, &aad, &prefixed_v1).is_err());

        // 2. Stripping `wf-ev2:` to force a v1 read must fail (Poly1305 tag covers non-empty AAD).
        let v2_payload = encrypt_event_payload_v2(&root_key, &aad, plaintext).unwrap();
        let stripped_v2 = v2_payload
            .strip_prefix(EVENT_ENVELOPE_V2_PREFIX)
            .expect("v2 prefix");
        assert!(decrypt_event_payload(&root_key, &aad, stripped_v2).is_err());

        // 3. Unknown versioned prefix fails closed with explicit error.
        let future_payload = format!("wf-ev3:{stripped_v2}");
        let err = decrypt_event_payload(&root_key, &aad, &future_payload).unwrap_err();
        assert!(err.contains("Unsupported event envelope version"), "{err}");

        // 4. Malformed base64 under `wf-ev2:` fails closed.
        assert!(decrypt_event_payload(&root_key, &aad, "wf-ev2:not-valid-b64!!!").is_err());
    }

    #[test]
    fn wf_ev2_rejects_invalid_key_version_and_invalid_timestamp_on_encrypt() {
        let root_key = crypto::generate_root_key();
        let mut bad_kv = sample_aad();
        bad_kv.payload_key_version = 0;
        assert!(encrypt_event_payload_v2(&root_key, &bad_kv, "{}").is_err());

        let mut bad_ts = sample_aad();
        bad_ts.client_timestamp = "UNTRUSTED_BAD_TIMESTAMP_MARKER";
        let err = encrypt_event_payload_v2(&root_key, &bad_ts, "{}").unwrap_err();
        assert_eq!(err, "Invalid event client_timestamp for wf-ev2 AAD");
        assert!(!err.contains("UNTRUSTED_BAD_TIMESTAMP_MARKER"));
    }

    #[test]
    fn golden_wf_ev2_vector_is_frozen() {
        // Golden vector: changing AAD framing, prefix, HKDF salt, or canonical timestamp
        // formatting will break cross-version compatibility with v3.14+ readers.
        // Do NOT regenerate this constant without bumping the envelope prefix.
        let aad = sample_aad();
        let plaintext = r#"{"entity":"account","op":"update","synthetic":true}"#;
        let expected = encrypt_v2_deterministic(GOLDEN_ROOT_KEY, GOLDEN_NONCE, &aad, plaintext);

        const GOLDEN_WF_EV2_PAYLOAD: &str =
            "wf-ev2:EBESExQVFhcYGRobHB0eHyAhIiMkJSYn7brSJciW2MoONxJygi9IFgeUhDvFUf/YUoNhtqjauHXwML5PYzMRGDBn5Nso0iPsVu2bTkIs7Y72YIeSHNX5ybuFSw==";

        assert_eq!(expected, GOLDEN_WF_EV2_PAYLOAD);
        assert_eq!(
            decrypt_event_payload(GOLDEN_ROOT_KEY, &aad, GOLDEN_WF_EV2_PAYLOAD).unwrap(),
            plaintext
        );
    }
}
