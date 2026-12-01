// Remote Mode config commands: the mode choice (Local vs Remote) and the
// remote server origin for a web build bundled in the Tauri shell.
//
// These are deliberately app-level, not profile-scoped: the existing
// `set_secret` command needs a `ProfileAccess`, and no profile exists yet at
// first run — and the value selects which database the app talks to, so it
// cannot live in that database. The value is a small JSON string
// (`{"mode":"local"}` or `{"mode":"remote","baseUrl":"https://..."}`) kept in
// the OS keychain via the same `SecretStore` the profile registry uses, under
// the app identifier so dev builds keep their own entry.
use tauri::AppHandle;
use wealthfolio_core::secrets::{SecretStore, REMOTE_MODE_CONFIG_KEY, REMOTE_MODE_SESSION_KEY};

use crate::secret_store::shared_secret_store;

fn store(app: &AppHandle) -> std::sync::Arc<dyn SecretStore> {
    shared_secret_store(&app.config().identifier)
}

/// Validate the stored JSON shape before accepting it: an object with
/// `mode: "local"`, or `mode: "remote"` with a bare http(s) origin as
/// `baseUrl`. Anything else is refused rather than persisted. The URL check
/// mirrors the frontend's `normalizeRemoteBaseUrl`: a stored value with a
/// path, credentials, query, or non-http(s) scheme would strand the app in
/// broken Remote Mode (the gate would report Remote while the adapter stays
/// same-origin), so it must never reach the store — including through a
/// tampered keychain entry or a direct `set_remote_mode_config` call.
fn validate_config(config: &str) -> Result<(), String> {
    let value: serde_json::Value =
        serde_json::from_str(config).map_err(|_| "REMOTE_MODE_CONFIG_INVALID".to_string())?;
    let mode = value
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "REMOTE_MODE_CONFIG_INVALID".to_string())?;
    match mode {
        "local" => Ok(()),
        "remote" => {
            let base_url = value.get("baseUrl").and_then(serde_json::Value::as_str);
            match base_url {
                Some(url) => validate_remote_url(url),
                _ => Err("REMOTE_MODE_CONFIG_INVALID".to_string()),
            }
        }
        _ => Err("REMOTE_MODE_CONFIG_INVALID".to_string()),
    }
}

/// A stored remote URL must be exactly its own bare origin: the parsed URL
/// re-serialized from its origin must equal the stored string. That rejects
/// paths, queries, fragments, embedded credentials, non-http(s) schemes,
/// and non-canonical forms (trailing slash, default port, uppercase host)
/// — all of which the frontend normalizes away before saving, so a stored
/// value that fails here was tampered with or written by another client.
fn validate_remote_url(url: &str) -> Result<(), String> {
    let invalid = || "REMOTE_MODE_CONFIG_INVALID".to_string();
    let parsed = reqwest::Url::parse(url).map_err(|_| invalid())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(invalid());
    }
    // Compare the stored string itself: `Url::parse` appends a trailing
    // `/` to `as_str()`, so only the raw input tells whether the stored
    // value was already the bare origin.
    if url != parsed.origin().ascii_serialization() {
        return Err(invalid());
    }
    Ok(())
}

fn public_error(error: wealthfolio_core::errors::Error) -> String {
    error.public_error().error_code
}

#[tauri::command]
pub async fn get_remote_mode_config(app: AppHandle) -> Result<Option<String>, String> {
    store(&app)
        .get_secret(REMOTE_MODE_CONFIG_KEY)
        .map_err(public_error)
}

#[tauri::command]
pub async fn set_remote_mode_config(app: AppHandle, config: String) -> Result<(), String> {
    validate_config(&config)?;
    store(&app)
        .set_secret(REMOTE_MODE_CONFIG_KEY, &config)
        .map_err(public_error)
}

#[tauri::command]
pub async fn clear_remote_mode_config(app: AppHandle) -> Result<(), String> {
    store(&app)
        .delete_secret(REMOTE_MODE_CONFIG_KEY)
        .map_err(public_error)
}

/// Generate a proof for the app's side of the OIDC handoff.
#[tauri::command]
pub fn create_remote_mode_oidc_proof() -> (String, String) {
    use sha2::{Digest, Sha256};
    let verifier = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let challenge = hex::encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// Read the stored Remote Mode session token (Bearer JWT). Null when no
/// session was stored, e.g. before the first login in the shell.
#[tauri::command]
pub async fn get_remote_mode_session_token(app: AppHandle) -> Result<Option<String>, String> {
    store(&app)
        .get_secret(REMOTE_MODE_SESSION_KEY)
        .map_err(public_error)
}

/// Persist the Remote Mode session token. The token is a JWT minted by the
/// server at login; an empty value is refused rather than stored.
#[tauri::command]
pub async fn set_remote_mode_session_token(app: AppHandle, token: String) -> Result<(), String> {
    if token.trim().is_empty() {
        return Err("REMOTE_MODE_SESSION_INVALID".to_string());
    }
    store(&app)
        .set_secret(REMOTE_MODE_SESSION_KEY, &token)
        .map_err(public_error)
}

/// Remove the stored Remote Mode session token (logout / session expired).
#[tauri::command]
pub async fn clear_remote_mode_session_token(app: AppHandle) -> Result<(), String> {
    store(&app)
        .delete_secret(REMOTE_MODE_SESSION_KEY)
        .map_err(public_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_configs_accepted() {
        assert!(validate_config(r#"{"mode":"local"}"#).is_ok());
        assert!(
            validate_config(r#"{"mode":"remote","baseUrl":"https://wealth.example.com"}"#).is_ok()
        );
        assert!(validate_config(r#"{"mode":"remote","baseUrl":"http://127.0.0.1:8080"}"#).is_ok());
        assert!(validate_config(r#"{"mode":"remote","baseUrl":"http://[::1]:8080"}"#).is_ok());
    }

    #[test]
    fn remote_url_must_be_a_bare_origin() {
        for url in [
            "https://wealth.example.com/",
            "https://wealth.example.com/api",
            "https://wealth.example.com?x=1",
            "https://wealth.example.com#frag",
            "https://user:pass@wealth.example.com",
            "https://wealth.example.com:443",
            "tauri://localhost",
            "ftp://wealth.example.com",
            "not a url",
            "",
        ] {
            assert!(validate_remote_url(url).is_err(), "{url}");
            assert!(
                validate_config(&format!(r#"{{"mode":"remote","baseUrl":{url:?}}}"#)).is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn malformed_configs_rejected() {
        for raw in [
            "",
            "not json",
            "{}",
            r#"{"mode":"remote"}"#,
            r#"{"mode":"remote","baseUrl":42}"#,
            r#"{"mode":"other"}"#,
        ] {
            assert!(validate_config(raw).is_err(), "{raw}");
        }
    }
}
