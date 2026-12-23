//! WebSocket realtime "poke" client for instant cross-device sync wakeups.
//!
//! Connects to `GET /api/v1/sync/realtime` using the same Bearer token,
//! `x-wf-device-id`, and Ed25519 request proof (`x-wf-sig*`) headers as REST
//! sync endpoints — no credentials ever appear in query strings.
//!
//! Security & reliability invariants:
//! - Receives only minimal zero-financial-data JSON pokes
//!   (`{"v":1,"kind":"sync","head_seq":N,"generation":G}`) and wakes the existing
//!   `DeviceSyncRuntimeState` pull cycle via `notify_sync_work_available()`.
//! - Uses bundled Mozilla roots (`webpki-root-certs`) + `aws-lc-rs` via `rustls`
//!   so TLS behaves identically on macOS, Linux, Windows, iOS, and Android.
//! - Uses Cloudflare's `"ping"` / `"pong"` text keepalive pair so idle sockets
//!   do not wake the server's hibernating Durable Object.
//! - Falls back seamlessly to periodic HTTP polling whenever disconnected.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use log::{debug, info, warn};
use rand::RngExt;
use serde::Deserialize;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use tokio_tungstenite::tungstenite::http::{HeaderName, HeaderValue, StatusCode};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{connect_async_tls_with_config, Connector};

use super::{
    sync_identity_can_run_background, CredentialStore, DeviceSyncRuntimeState, ReplayStore,
};
use crate::signing::{
    sign_http_request, DeviceSigningKeyPair, DEVICE_CONTENT_DIGEST_HEADER, DEVICE_SIG_HEADER,
    DEVICE_SIG_INPUT_HEADER,
};

/// Protocol version accepted for incoming realtime poke frames.
const REALTIME_PROTOCOL_VERSION: u32 = 1;
/// Interval between application-level `"ping"` keepalives (handled by DO auto-response).
const REALTIME_PING_INTERVAL: Duration = Duration::from_secs(45);
/// Maximum wait for `"pong"` (or any server frame) after sending `"ping"`.
const REALTIME_PONG_TIMEOUT: Duration = Duration::from_secs(15);
/// Timeout for establishing the TCP/TLS/WebSocket upgrade handshake.
const REALTIME_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Minimum duration a socket must remain healthy before resetting backoff.
const REALTIME_HEALTHY_RESET_AFTER: Duration = Duration::from_secs(30);
/// Base reconnect delay on transient network failures.
const REALTIME_BASE_BACKOFF_SECS: u64 = 2;
/// Maximum reconnect delay on repeated transient failures.
const REALTIME_MAX_BACKOFF_SECS: u64 = 120;
/// Backoff after 401/403/404/426/501/503 or close code 4003 to avoid reconnect storms.
const REALTIME_LONG_BACKOFF_SECS: u64 = 5 * 60;
/// Minimum reconnect delay after being superseded by another socket for this device.
const REALTIME_SUPERSEDED_BACKOFF_SECS: u64 = 5;
/// Close code sent by Cloud when this device was revoked or the sync group was reset.
const REALTIME_CLOSE_REVOKED_OR_RESET: u16 = 4003;
/// Close code sent by Cloud when a newer connection from this device replaced this socket.
const REALTIME_CLOSE_SUPERSEDED: u16 = 4001;
const REALTIME_PING_TEXT: &str = "ping";
const REALTIME_PONG_TEXT: &str = "pong";

const HEADER_DEVICE_ID: HeaderName = HeaderName::from_static("x-wf-device-id");
const HEADER_SYNC_VERSION: HeaderName = HeaderName::from_static("x-wf-sync-version");
const HEADER_CONTENT_DIGEST: HeaderName = HeaderName::from_static(DEVICE_CONTENT_DIGEST_HEADER);
const HEADER_SIG_INPUT: HeaderName = HeaderName::from_static(DEVICE_SIG_INPUT_HEADER);
const HEADER_SIG: HeaderName = HeaderName::from_static(DEVICE_SIG_HEADER);

/// Shared `rustls` client configuration using bundled Mozilla root certificates
/// and an explicit `aws-lc-rs` crypto provider (preventing default-provider panics
/// when multiple crypto crates exist in the workspace).
static REALTIME_TLS_CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
    let mut root_store = rustls::RootCertStore::empty();
    let (added, _ignored) = root_store
        .add_parsable_certificates(webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned());
    debug_assert!(added > 0, "bundled Mozilla root store must not be empty");
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("aws_lc_rs default TLS protocol versions must be valid")
        .with_root_certificates(root_store)
        .with_no_client_auth();
    Arc::new(config)
});

pub(crate) fn realtime_tls_connector() -> Connector {
    Connector::Rustls(Arc::clone(&REALTIME_TLS_CONFIG))
}

/// Minimal zero-financial-data poke frame emitted by Cloud `SyncRealtimeHub`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct SyncPokeFrame {
    pub v: u32,
    pub kind: String,
    pub head_seq: i64,
    pub generation: i32,
}

/// Parse a server text frame into a validated poke notification, returning `None`
/// for malformed JSON, unknown future versions, or non-sync kinds.
pub(crate) fn parse_sync_poke_frame(raw: &str) -> Option<SyncPokeFrame> {
    let frame: SyncPokeFrame = serde_json::from_str(raw).ok()?;
    if frame.v != REALTIME_PROTOCOL_VERSION || frame.kind != "sync" {
        return None;
    }
    if frame.head_seq < 0 || frame.generation <= 0 {
        return None;
    }
    Some(frame)
}

/// Derive the `wss://.../api/v1/sync/realtime` (or `ws://...` for local HTTP)
/// endpoint from the configured Cloud API base URL.
pub(crate) fn build_realtime_ws_url(base_url: &str) -> Result<reqwest::Url, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Empty Cloud API base URL".to_string());
    }
    let mut url =
        reqwest::Url::parse(trimmed).map_err(|err| format!("Invalid Cloud API base URL: {err}"))?;
    let ws_scheme = match url.scheme() {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        other => {
            return Err(format!(
                "Unsupported Cloud API scheme for realtime WebSocket: {other}"
            ));
        }
    };
    url.set_scheme(ws_scheme)
        .map_err(|_| "Failed to switch Cloud API URL to WebSocket scheme".to_string())?;
    let base_path = url.path().trim_end_matches('/');
    url.set_path(&format!("{base_path}/api/v1/sync/realtime"));
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

/// Build an authenticated, optionally Ed25519-signed WebSocket upgrade request.
pub(crate) fn build_signed_upgrade_request(
    ws_url: &reqwest::Url,
    token: &str,
    device_id: &str,
    signing_key: Option<&DeviceSigningKeyPair>,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, String> {
    let mut request = ws_url
        .as_str()
        .into_client_request()
        .map_err(|err| format!("Failed to construct WebSocket upgrade request: {err}"))?;

    let headers = request.headers_mut();
    let auth_value = HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| "Invalid access token header value".to_string())?;
    let device_value = HeaderValue::from_str(device_id)
        .map_err(|_| "Invalid device ID header value".to_string())?;
    let sync_version_value = HeaderValue::from(wealthfolio_core::sync::SNAPSHOT_SCHEMA_VERSION);

    headers.insert(AUTHORIZATION, auth_value);
    headers.insert(HEADER_DEVICE_ID, device_value);
    headers.insert(HEADER_SYNC_VERSION, sync_version_value);

    if let Some(keypair) = signing_key {
        let signed = sign_http_request(keypair, "GET", ws_url, device_id, b"");
        headers.insert(
            HEADER_CONTENT_DIGEST,
            HeaderValue::from_str(&signed.content_digest)
                .map_err(|_| "Invalid content digest header".to_string())?,
        );
        headers.insert(
            HEADER_SIG_INPUT,
            HeaderValue::from_str(&signed.sig_input)
                .map_err(|_| "Invalid signature input header".to_string())?,
        );
        headers.insert(
            HEADER_SIG,
            HeaderValue::from_str(&signed.sig)
                .map_err(|_| "Invalid signature header".to_string())?,
        );
    }

    Ok(request)
}

#[derive(Debug, Clone, Copy)]
struct RealtimeConfig {
    ping_interval: Duration,
    pong_timeout: Duration,
    connect_timeout: Duration,
    healthy_reset_after: Duration,
    base_backoff: Duration,
    max_backoff: Duration,
    long_backoff: Duration,
    superseded_backoff: Duration,
}

impl Default for RealtimeConfig {
    fn default() -> Self {
        Self {
            ping_interval: REALTIME_PING_INTERVAL,
            pong_timeout: REALTIME_PONG_TIMEOUT,
            connect_timeout: REALTIME_CONNECT_TIMEOUT,
            healthy_reset_after: REALTIME_HEALTHY_RESET_AFTER,
            base_backoff: Duration::from_secs(REALTIME_BASE_BACKOFF_SECS),
            max_backoff: Duration::from_secs(REALTIME_MAX_BACKOFF_SECS),
            long_backoff: Duration::from_secs(REALTIME_LONG_BACKOFF_SECS),
            superseded_backoff: Duration::from_secs(REALTIME_SUPERSEDED_BACKOFF_SECS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionExit {
    Transient,
    Superseded,
    RevokedOrReset,
    LongBackoff,
    RetryAfter(Duration),
}

struct ConnectedGuard<'a>(&'a DeviceSyncRuntimeState);

impl<'a> ConnectedGuard<'a> {
    fn enter(runtime: &'a DeviceSyncRuntimeState) -> Self {
        runtime.set_realtime_connected(true);
        Self(runtime)
    }
}

impl Drop for ConnectedGuard<'_> {
    fn drop(&mut self) {
        self.0.set_realtime_connected(false);
    }
}

fn compute_backoff_with_jitter(attempt: u32, base: Duration, max: Duration) -> Duration {
    let shift = attempt.min(10);
    let factor = 1_u64.checked_shl(shift).unwrap_or(u64::MAX);
    let base_ms = base.as_millis().min(u64::MAX as u128) as u64;
    let max_ms = max.as_millis().min(u64::MAX as u128) as u64;
    let exp_ms = base_ms.saturating_mul(factor).min(max_ms);
    let jitter_window = exp_ms.max(1);
    let jitter_ms = rand::rng().random_range(0..jitter_window);
    Duration::from_millis(
        exp_ms
            .saturating_add(jitter_ms)
            .min(max_ms.saturating_add(max_ms / 2)),
    )
}

fn parse_retry_after(
    headers: &tokio_tungstenite::tungstenite::http::HeaderMap,
) -> Option<Duration> {
    let raw = headers.get("retry-after")?.to_str().ok()?.trim();
    let secs = raw.parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.clamp(10, 600)))
}

fn classify_http_rejection(
    status: StatusCode,
    headers: &tokio_tungstenite::tungstenite::http::HeaderMap,
) -> (SessionExit, bool) {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => (SessionExit::LongBackoff, true),
        StatusCode::NOT_FOUND
        | StatusCode::UPGRADE_REQUIRED
        | StatusCode::NOT_IMPLEMENTED
        | StatusCode::SERVICE_UNAVAILABLE => (SessionExit::LongBackoff, false),
        StatusCode::TOO_MANY_REQUESTS => {
            let exit = parse_retry_after(headers)
                .map(SessionExit::RetryAfter)
                .unwrap_or(SessionExit::Transient);
            (exit, false)
        }
        _ => (SessionExit::Transient, false),
    }
}

/// Long-running background WebSocket loop attached to `DeviceSyncRuntimeState`.
///
/// Exits automatically when `cancel_rx` resolves (because the paired background
/// worker exited or was aborted), when the cloud session/identity disappears, or
/// when `DeviceSyncRuntimeState::ensure_background_stopped` aborts the task.
pub(super) async fn run_realtime_loop<P>(
    runtime: Arc<DeviceSyncRuntimeState>,
    ports: Arc<P>,
    cancel_rx: tokio::sync::oneshot::Receiver<()>,
) where
    P: ReplayStore + CredentialStore + Send + Sync + 'static,
{
    run_realtime_loop_with_config(runtime, ports, RealtimeConfig::default(), cancel_rx).await;
}

async fn run_realtime_loop_with_config<P>(
    runtime: Arc<DeviceSyncRuntimeState>,
    ports: Arc<P>,
    config: RealtimeConfig,
    mut cancel_rx: tokio::sync::oneshot::Receiver<()>,
) where
    P: ReplayStore + CredentialStore + Send + Sync + 'static,
{
    tokio::select! {
        _ = &mut cancel_rx => {
            runtime.set_realtime_connected(false);
        }
        _ = run_realtime_loop_inner(Arc::clone(&runtime), ports, config) => {}
    }
}

async fn run_realtime_loop_inner<P>(
    runtime: Arc<DeviceSyncRuntimeState>,
    ports: Arc<P>,
    config: RealtimeConfig,
) where
    P: ReplayStore + CredentialStore + Send + Sync + 'static,
{
    let Some(base_url) = ports.realtime_api_base_url() else {
        return;
    };
    let ws_url = match build_realtime_ws_url(&base_url) {
        Ok(url) => url,
        Err(err) => {
            warn!("[DeviceSync] Realtime sync disabled: {err}");
            return;
        }
    };

    let mut consecutive_failures: u32 = 0;
    let mut woke_for_auth_rejection = false;
    let mut logged_connect_failure = false;

    loop {
        match ports.has_cloud_session() {
            Ok(true) => {}
            Ok(false) => break,
            Err(err) => {
                debug!("[DeviceSync] Realtime session check failed: {err}");
                tokio::time::sleep(config.long_backoff).await;
                continue;
            }
        }

        let identity = ports.get_sync_identity();
        if !sync_identity_can_run_background(identity.clone()) {
            break;
        }
        let Some(device_id) = identity.and_then(|id| id.device_id) else {
            break;
        };

        if ports.is_sync_paused().await.unwrap_or(false) {
            tokio::time::sleep(config.long_backoff).await;
            continue;
        }

        let token = match ports.get_access_token().await {
            Ok(token) if !token.trim().is_empty() => token,
            Ok(_) => {
                tokio::time::sleep(config.long_backoff).await;
                continue;
            }
            Err(err) => {
                debug!("[DeviceSync] Realtime token unavailable: {err}");
                let delay = compute_backoff_with_jitter(
                    consecutive_failures,
                    config.base_backoff,
                    config.max_backoff,
                );
                consecutive_failures = consecutive_failures.saturating_add(1);
                tokio::time::sleep(delay).await;
                continue;
            }
        };

        let signing_key = match ports.load_realtime_signing_key() {
            Ok(key) => key,
            Err(err) => {
                warn!("[DeviceSync] Failed to load device signing key for realtime WS: {err}");
                tokio::time::sleep(config.long_backoff).await;
                continue;
            }
        };

        let request =
            match build_signed_upgrade_request(&ws_url, &token, &device_id, signing_key.as_ref()) {
                Ok(req) => req,
                Err(err) => {
                    warn!("[DeviceSync] Failed to build realtime WS request: {err}");
                    tokio::time::sleep(config.long_backoff).await;
                    continue;
                }
            };

        let connect_result = tokio::time::timeout(
            config.connect_timeout,
            connect_async_tls_with_config(request, None, false, Some(realtime_tls_connector())),
        )
        .await;

        let (ws_stream, _response) = match connect_result {
            Ok(Ok(pair)) => pair,
            Ok(Err(WsError::Http(resp))) => {
                let status = resp.status();
                let (exit, should_wake) = classify_http_rejection(status, resp.headers());
                if !logged_connect_failure {
                    info!(
                        "[DeviceSync] Realtime WebSocket unavailable (status={}); continuing with periodic polling",
                        status.as_u16()
                    );
                    logged_connect_failure = true;
                } else {
                    debug!(
                        "[DeviceSync] Realtime WS handshake rejected status={} wake={}",
                        status.as_u16(),
                        should_wake
                    );
                }
                if should_wake && !woke_for_auth_rejection {
                    woke_for_auth_rejection = true;
                    runtime.notify_remote_sync_work_available();
                }
                let delay = match exit {
                    SessionExit::LongBackoff => config.long_backoff,
                    SessionExit::RetryAfter(d) => d,
                    _ => {
                        let d = compute_backoff_with_jitter(
                            consecutive_failures,
                            config.base_backoff,
                            config.max_backoff,
                        );
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        d
                    }
                };
                tokio::time::sleep(delay).await;
                continue;
            }
            Ok(Err(err)) => {
                if !logged_connect_failure {
                    info!(
                        "[DeviceSync] Realtime WebSocket unavailable ({err}); continuing with periodic polling"
                    );
                    logged_connect_failure = true;
                } else {
                    debug!("[DeviceSync] Realtime WS connect failed: {err}");
                }
                let delay = compute_backoff_with_jitter(
                    consecutive_failures,
                    config.base_backoff,
                    config.max_backoff,
                );
                consecutive_failures = consecutive_failures.saturating_add(1);
                tokio::time::sleep(delay).await;
                continue;
            }
            Err(_) => {
                if !logged_connect_failure {
                    info!(
                        "[DeviceSync] Realtime WebSocket connect timed out; continuing with periodic polling"
                    );
                    logged_connect_failure = true;
                } else {
                    debug!("[DeviceSync] Realtime WS connect timed out");
                }
                let delay = compute_backoff_with_jitter(
                    consecutive_failures,
                    config.base_backoff,
                    config.max_backoff,
                );
                consecutive_failures = consecutive_failures.saturating_add(1);
                tokio::time::sleep(delay).await;
                continue;
            }
        };

        let connected_at = Instant::now();
        let _connected_guard = ConnectedGuard::enter(&runtime);
        woke_for_auth_rejection = false;
        logged_connect_failure = false;
        info!("[DeviceSync] Realtime WebSocket connected");

        // Trigger a remote catch-up wake on connect (including first connect)
        // so edits landing between startup pull and socket open aren't delayed.
        // Uses remote wake so explicit engine backoffs/holds are never cancelled.
        runtime.notify_remote_sync_work_available();

        let exit = drive_connected_session(ws_stream, &runtime, config).await;
        drop(_connected_guard);

        if connected_at.elapsed() >= config.healthy_reset_after {
            consecutive_failures = 0;
        }

        let delay = match exit {
            SessionExit::RevokedOrReset => {
                info!("[DeviceSync] Realtime WS closed for revocation/reset; waking sync engine");
                runtime.notify_sync_work_available();
                config.long_backoff
            }
            SessionExit::Superseded => {
                debug!("[DeviceSync] Realtime WS superseded by newer connection");
                let d = compute_backoff_with_jitter(
                    consecutive_failures,
                    config.superseded_backoff,
                    config.max_backoff,
                );
                consecutive_failures = consecutive_failures.saturating_add(1);
                d
            }
            SessionExit::LongBackoff => config.long_backoff,
            SessionExit::RetryAfter(d) => d,
            SessionExit::Transient => {
                let d = compute_backoff_with_jitter(
                    consecutive_failures,
                    config.base_backoff,
                    config.max_backoff,
                );
                consecutive_failures = consecutive_failures.saturating_add(1);
                d
            }
        };

        tokio::time::sleep(delay).await;
    }
}

async fn drive_connected_session<S>(
    ws_stream: S,
    runtime: &DeviceSyncRuntimeState,
    config: RealtimeConfig,
) -> SessionExit
where
    S: futures::Stream<Item = Result<Message, WsError>>
        + futures::Sink<Message, Error = WsError>
        + Unpin,
{
    let (mut sink, mut stream) = ws_stream.split();
    let ping_sleep = tokio::time::sleep(config.ping_interval);
    tokio::pin!(ping_sleep);
    let mut waiting_for_pong = false;
    let pong_sleep = tokio::time::sleep(config.pong_timeout);
    tokio::pin!(pong_sleep);

    loop {
        tokio::select! {
            _ = &mut ping_sleep, if !waiting_for_pong => {
                if let Err(err) = sink.send(Message::Text(REALTIME_PING_TEXT.into())).await {
                    debug!("[DeviceSync] Realtime WS ping send failed: {err}");
                    return SessionExit::Transient;
                }
                waiting_for_pong = true;
                pong_sleep.as_mut().reset(tokio::time::Instant::now() + config.pong_timeout);
            }
            _ = &mut pong_sleep, if waiting_for_pong => {
                debug!("[DeviceSync] Realtime WS keepalive pong timed out");
                let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
                return SessionExit::Transient;
            }
            maybe_frame = stream.next() => {
                match maybe_frame {
                    Some(Ok(Message::Text(text))) => {
                        waiting_for_pong = false;
                        ping_sleep.as_mut().reset(tokio::time::Instant::now() + config.ping_interval);

                        let payload = text.as_str();
                        if payload == REALTIME_PONG_TEXT {
                            continue;
                        }
                        if let Some(poke) = parse_sync_poke_frame(payload) {
                            debug!(
                                "[DeviceSync] Realtime poke received head_seq={} generation={}",
                                poke.head_seq, poke.generation
                            );
                            runtime.notify_remote_sync_work_available();
                        } else {
                            debug!("[DeviceSync] Ignoring unrecognized realtime text frame");
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        waiting_for_pong = false;
                        ping_sleep.as_mut().reset(tokio::time::Instant::now() + config.ping_interval);
                        if sink.send(Message::Pong(data)).await.is_err() {
                            return SessionExit::Transient;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {
                        waiting_for_pong = false;
                        ping_sleep.as_mut().reset(tokio::time::Instant::now() + config.ping_interval);
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let code = frame.as_ref().map(|f| u16::from(f.code));
                        return match code {
                            Some(REALTIME_CLOSE_REVOKED_OR_RESET) => SessionExit::RevokedOrReset,
                            Some(REALTIME_CLOSE_SUPERSEDED) => SessionExit::Superseded,
                            _ => SessionExit::Transient,
                        };
                    }
                    Some(Ok(Message::Binary(_) | Message::Frame(_))) => {
                        waiting_for_pong = false;
                        ping_sleep.as_mut().reset(tokio::time::Instant::now() + config.ping_interval);
                    }
                    Some(Err(err)) => {
                        debug!("[DeviceSync] Realtime WS read error: {err}");
                        return SessionExit::Transient;
                    }
                    None => {
                        return SessionExit::Transient;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;
    use tokio_tungstenite::accept_hdr_async;
    use tokio_tungstenite::tungstenite::handshake::server::{
        ErrorResponse, Request as ServerRequest, Response as ServerResponse,
    };
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    use wealthfolio_core::sync::SyncEngineStatus;

    use crate::engine::{OutboxStore, ReplayEvent, SyncIdentity, SyncTransport, TransportError};
    use crate::signing::{
        build_request_signature_base, compute_content_digest_header, verify_ed25519_signature,
    };
    use crate::{
        ReconcileReadyStateResponse, SyncCursorResponse, SyncPullResponse, SyncPushRequest,
        SyncPushResponse, SyncState,
    };

    #[derive(Clone)]
    struct RealtimeTestPorts {
        base_url: Option<String>,
        device_id: String,
        token: String,
        signing_key: Option<DeviceSigningKeyPair>,
        has_session: Arc<std::sync::atomic::AtomicBool>,
    }

    #[async_trait]
    impl OutboxStore for RealtimeTestPorts {
        async fn list_pending_outbox(
            &self,
            _limit: i64,
        ) -> Result<Vec<wealthfolio_core::sync::SyncOutboxEvent>, String> {
            Ok(vec![])
        }
        async fn mark_outbox_dead(
            &self,
            _event_ids: Vec<String>,
            _error_message: Option<String>,
            _error_code: Option<String>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn mark_outbox_sent(&self, _event_ids: Vec<String>) -> Result<(), String> {
            Ok(())
        }
        async fn schedule_outbox_retry(
            &self,
            _event_ids: Vec<String>,
            _delay_seconds: i64,
            _error_message: Option<String>,
            _error_code: Option<String>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn mark_push_completed(&self) -> Result<(), String> {
            Ok(())
        }
        async fn has_pending_outbox(&self) -> Result<bool, String> {
            Ok(false)
        }
        async fn next_outbox_retry_at(&self) -> Result<Option<String>, String> {
            Ok(None)
        }
        async fn known_outbox_event_ids(
            &self,
            _event_ids: Vec<String>,
        ) -> Result<std::collections::HashSet<String>, String> {
            Ok(std::collections::HashSet::new())
        }
    }

    #[async_trait]
    impl ReplayStore for RealtimeTestPorts {
        async fn acquire_cycle_lock(&self) -> Result<i64, String> {
            Ok(1)
        }
        async fn verify_cycle_lock(&self, _lock_version: i64) -> Result<bool, String> {
            Ok(true)
        }
        async fn get_cursor(&self) -> Result<i64, String> {
            Ok(0)
        }
        async fn set_cursor(&self, _cursor: i64) -> Result<(), String> {
            Ok(())
        }
        async fn apply_remote_events_lww_batch(
            &self,
            _events: Vec<ReplayEvent>,
        ) -> Result<usize, String> {
            Ok(0)
        }
        async fn apply_remote_event_lww(&self, _event: ReplayEvent) -> Result<bool, String> {
            Ok(false)
        }
        async fn mark_pull_completed(&self) -> Result<(), String> {
            Ok(())
        }
        async fn mark_cycle_outcome(
            &self,
            _status: String,
            _duration_ms: i64,
            _next_retry_at: Option<String>,
        ) -> Result<(), String> {
            Ok(())
        }
        async fn mark_engine_error(&self, _message: String) -> Result<(), String> {
            Ok(())
        }
        async fn prune_sync_outbox(
            &self,
            _sent_before: chrono::DateTime<chrono::Utc>,
            _dead_before: chrono::DateTime<chrono::Utc>,
        ) -> Result<usize, String> {
            Ok(0)
        }
        async fn prune_applied_events_up_to_seq(&self, _seq: i64) -> Result<(), String> {
            Ok(())
        }
        async fn get_engine_status(&self) -> Result<SyncEngineStatus, String> {
            Ok(SyncEngineStatus {
                cursor: 0,
                last_push_at: None,
                last_pull_at: None,
                last_error: None,
                consecutive_failures: 0,
                next_retry_at: None,
                last_cycle_status: None,
                last_cycle_duration_ms: None,
                last_successful_check_at: None,
                waiting_to_send: 0,
                unresolved_outgoing: 0,
                update_needed: false,
                paused: false,
                portfolio_sync_enabled: true,
            })
        }
    }

    #[async_trait]
    impl SyncTransport for RealtimeTestPorts {
        async fn get_events_cursor(
            &self,
            _token: &str,
            _device_id: &str,
        ) -> Result<SyncCursorResponse, TransportError> {
            unreachable!()
        }
        async fn push_events(
            &self,
            _token: &str,
            _device_id: &str,
            _request: SyncPushRequest,
        ) -> Result<SyncPushResponse, TransportError> {
            unreachable!()
        }
        async fn pull_events(
            &self,
            _token: &str,
            _device_id: &str,
            _from_cursor: Option<i64>,
            _limit: Option<i64>,
        ) -> Result<SyncPullResponse, TransportError> {
            unreachable!()
        }
        async fn get_reconcile_ready_state(
            &self,
            _token: &str,
            _device_id: &str,
        ) -> Result<ReconcileReadyStateResponse, TransportError> {
            unreachable!()
        }
    }

    #[async_trait]
    impl CredentialStore for RealtimeTestPorts {
        fn has_cloud_session(&self) -> Result<bool, String> {
            Ok(self.has_session.load(Ordering::Relaxed))
        }
        fn get_sync_identity(&self) -> Option<SyncIdentity> {
            Some(SyncIdentity {
                device_id: Some(self.device_id.clone()),
                root_key: Some("root-key".to_string()),
                key_version: Some(1),
            })
        }
        async fn get_access_token(&self) -> Result<String, String> {
            Ok(self.token.clone())
        }
        async fn get_sync_state(&self) -> Result<SyncState, String> {
            Ok(SyncState::Ready)
        }
        async fn persist_device_config(&self, _identity: &SyncIdentity, _trust_state: &str) {}
        fn realtime_api_base_url(&self) -> Option<String> {
            self.base_url.clone()
        }
        fn load_realtime_signing_key(&self) -> Result<Option<DeviceSigningKeyPair>, String> {
            Ok(self.signing_key.clone())
        }
    }

    fn fast_config() -> RealtimeConfig {
        RealtimeConfig {
            ping_interval: Duration::from_millis(80),
            pong_timeout: Duration::from_millis(60),
            connect_timeout: Duration::from_secs(2),
            healthy_reset_after: Duration::from_millis(100),
            base_backoff: Duration::from_millis(25),
            max_backoff: Duration::from_millis(100),
            long_backoff: Duration::from_secs(10),
            superseded_backoff: Duration::from_millis(40),
        }
    }

    #[test]
    fn tls_connector_initializes_without_default_provider_panic() {
        let connector = realtime_tls_connector();
        assert!(matches!(connector, Connector::Rustls(_)));
    }

    #[test]
    fn builds_ws_urls_from_http_and_https_bases() {
        assert_eq!(
            build_realtime_ws_url("https://api.wealthfolio.app/")
                .unwrap()
                .as_str(),
            "wss://api.wealthfolio.app/api/v1/sync/realtime"
        );
        assert_eq!(
            build_realtime_ws_url("http://127.0.0.1:8787")
                .unwrap()
                .as_str(),
            "ws://127.0.0.1:8787/api/v1/sync/realtime"
        );
        assert!(build_realtime_ws_url("ftp://example.com").is_err());
        assert!(build_realtime_ws_url("   ").is_err());
    }

    #[test]
    fn parses_valid_v1_poke_and_rejects_malformed_or_future_frames() {
        assert_eq!(
            parse_sync_poke_frame(r#"{"v":1,"kind":"sync","head_seq":42,"generation":2}"#),
            Some(SyncPokeFrame {
                v: 1,
                kind: "sync".to_string(),
                head_seq: 42,
                generation: 2,
            })
        );
        assert_eq!(
            parse_sync_poke_frame(r#"{"v":1,"kind":"sync","head_seq":0,"generation":1}"#),
            Some(SyncPokeFrame {
                v: 1,
                kind: "sync".to_string(),
                head_seq: 0,
                generation: 1,
            })
        );
        assert!(
            parse_sync_poke_frame(r#"{"v":2,"kind":"sync","head_seq":1,"generation":1}"#).is_none()
        );
        assert!(
            parse_sync_poke_frame(r#"{"v":1,"kind":"other","head_seq":1,"generation":1}"#)
                .is_none()
        );
        assert!(
            parse_sync_poke_frame(r#"{"v":1,"kind":"sync","head_seq":-1,"generation":1}"#)
                .is_none()
        );
        assert!(
            parse_sync_poke_frame(r#"{"v":1,"kind":"sync","head_seq":1,"generation":0}"#).is_none()
        );
        assert!(parse_sync_poke_frame("not-json").is_none());
    }

    #[test]
    fn classifies_http_rejections_without_reconnect_storms() {
        let empty = tokio_tungstenite::tungstenite::http::HeaderMap::new();
        assert_eq!(
            classify_http_rejection(StatusCode::UNAUTHORIZED, &empty),
            (SessionExit::LongBackoff, true)
        );
        assert_eq!(
            classify_http_rejection(StatusCode::FORBIDDEN, &empty),
            (SessionExit::LongBackoff, true)
        );
        assert_eq!(
            classify_http_rejection(StatusCode::SERVICE_UNAVAILABLE, &empty),
            (SessionExit::LongBackoff, false)
        );
        assert_eq!(
            classify_http_rejection(StatusCode::NOT_FOUND, &empty),
            (SessionExit::LongBackoff, false)
        );

        let mut retry_headers = tokio_tungstenite::tungstenite::http::HeaderMap::new();
        retry_headers.insert("retry-after", HeaderValue::from_static("45"));
        assert_eq!(
            classify_http_rejection(StatusCode::TOO_MANY_REQUESTS, &retry_headers),
            (SessionExit::RetryAfter(Duration::from_secs(45)), false)
        );
    }

    #[derive(Clone)]
    struct CapturedUpgradeHeaders {
        path: String,
        auth: String,
        device_id: String,
        content_digest: String,
        sig_input: String,
        sig: String,
    }

    #[tokio::test]
    #[allow(clippy::result_large_err)]
    async fn signed_upgrade_delivers_poke_and_handles_ping_pong_and_revocation() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let keypair = DeviceSigningKeyPair::generate();
        let expected_pubkey = keypair.public_key_b64();
        let device_id = "019b606a-e90b-76a3-94ef-f719b67faa90".to_string();
        let expected_device = device_id.clone();

        let captured_headers: Arc<std::sync::Mutex<Option<CapturedUpgradeHeaders>>> =
            Arc::new(std::sync::Mutex::new(None));
        let captured_headers_srv = Arc::clone(&captured_headers);
        let (ping_tx, mut ping_rx) = mpsc::unbounded_channel::<String>();
        let (send_cmd_tx, mut send_cmd_rx) = mpsc::unbounded_channel::<Message>();

        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let headers_slot = Arc::clone(&captured_headers_srv);
            let ws = accept_hdr_async(
                tcp,
                move |req: &ServerRequest,
                      resp: ServerResponse|
                      -> Result<ServerResponse, ErrorResponse> {
                    let h = req.headers();
                    let captured = CapturedUpgradeHeaders {
                        path: req.uri().path().to_string(),
                        auth: h
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string(),
                        device_id: h
                            .get("x-wf-device-id")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string(),
                        content_digest: h
                            .get("x-wf-content-digest")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string(),
                        sig_input: h
                            .get("x-wf-sig-input")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string(),
                        sig: h
                            .get("x-wf-sig")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string(),
                    };
                    *headers_slot.lock().unwrap() = Some(captured);
                    Ok(resp)
                },
            )
            .await
            .unwrap();

            let (mut tx, mut rx) = ws.split();
            loop {
                tokio::select! {
                    Some(cmd) = send_cmd_rx.recv() => {
                        let is_close = matches!(cmd, Message::Close(_));
                        let _ = tx.send(cmd).await;
                        if is_close {
                            break;
                        }
                    }
                    Some(Ok(msg)) = rx.next() => {
                        if let Message::Text(text) = msg {
                            let _ = ping_tx.send(text.to_string());
                            if text.as_str() == REALTIME_PING_TEXT {
                                let _ = tx.send(Message::Text(REALTIME_PONG_TEXT.into())).await;
                            }
                        }
                    }
                    else => break,
                }
            }
        });

        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let ports = Arc::new(RealtimeTestPorts {
            base_url: Some(format!("http://{addr}")),
            device_id: device_id.clone(),
            token: "test-jwt-token".to_string(),
            signing_key: Some(keypair),
            has_session: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        });

        let rt_clone = Arc::clone(&runtime);
        let ports_clone = Arc::clone(&ports);
        let (_cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            run_realtime_loop_with_config(rt_clone, ports_clone, fast_config(), cancel_rx).await;
        });

        // Wait for connection.
        tokio::time::timeout(Duration::from_secs(2), async {
            while !runtime.is_realtime_connected() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("realtime WS should connect");

        // Verify signed upgrade headers match Cloud's Ed25519 verification contract.
        let captured = captured_headers
            .lock()
            .unwrap()
            .clone()
            .expect("server must capture upgrade headers");
        assert_eq!(captured.path, "/api/v1/sync/realtime");
        assert_eq!(captured.auth, "Bearer test-jwt-token");
        assert_eq!(captured.device_id, expected_device);
        assert_eq!(captured.content_digest, compute_content_digest_header(b""));
        let sig_params = captured
            .sig_input
            .strip_prefix("sig1=")
            .expect("sig1= prefix");
        let sig_b64 = captured
            .sig
            .strip_prefix("sig1=:")
            .and_then(|s| s.strip_suffix(':'))
            .expect("sig1=:b64: format");
        let base = build_request_signature_base(
            "GET",
            &captured.path,
            "?",
            &captured.device_id,
            &captured.content_digest,
            sig_params,
        );
        verify_ed25519_signature(&expected_pubkey, &base, sig_b64)
            .expect("WS upgrade Ed25519 signature must verify");

        // Initial connect triggers a remote catch-up wake.
        tokio::time::timeout(Duration::from_secs(1), runtime.wait_for_remote_sync_work())
            .await
            .expect("initial connect must schedule a remote catch-up wake");

        // Verify keepalive "ping" reaches server and gets "pong" without disconnecting.
        let ping_text = tokio::time::timeout(Duration::from_secs(1), ping_rx.recv())
            .await
            .expect("ping must arrive")
            .expect("ping channel open");
        assert_eq!(ping_text, REALTIME_PING_TEXT);
        assert!(runtime.is_realtime_connected());

        // Send a valid poke frame and confirm runtime wakes via the remote wake channel.
        let wake_wait = runtime.wait_for_remote_sync_work();
        tokio::pin!(wake_wait);
        send_cmd_tx
            .send(Message::Text(
                r#"{"v":1,"kind":"sync","head_seq":12,"generation":1}"#.into(),
            ))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), wake_wait)
            .await
            .expect("poke must wake sync engine");

        // Close with 4003 (device_revoked): must disconnect, wake engine immediately, and back off cleanly.
        let revoke_wake = runtime.wait_for_sync_work();
        tokio::pin!(revoke_wake);
        send_cmd_tx
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::Library(REALTIME_CLOSE_REVOKED_OR_RESET),
                reason: "device_revoked".into(),
            })))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), revoke_wake)
            .await
            .expect("4003 close must wake sync engine");
        tokio::time::timeout(Duration::from_secs(1), async {
            while runtime.is_realtime_connected() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("realtime_connected must clear after close");

        handle.abort();
        let _ = handle.await;
        let _ = server.await;
    }

    #[tokio::test]
    async fn pong_timeout_triggers_reconnect_and_catches_up() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let connections_srv = Arc::clone(&connections);

        let server = tokio::spawn(async move {
            // Connection 1: silently ignore pings so client hits pong timeout and reconnects.
            let (tcp1, _) = listener.accept().await.unwrap();
            connections_srv.fetch_add(1, Ordering::SeqCst);
            let mut ws1 = tokio_tungstenite::accept_async(tcp1).await.unwrap();
            let _first_ping = ws1.next().await;

            // Connection 2: accept reconnect.
            let (tcp2, _) = listener.accept().await.unwrap();
            connections_srv.fetch_add(1, Ordering::SeqCst);
            let _ws2 = tokio_tungstenite::accept_async(tcp2).await.unwrap();
            std::future::pending::<()>().await;
        });

        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let ports = Arc::new(RealtimeTestPorts {
            base_url: Some(format!("http://{addr}")),
            device_id: "019b606a-e90b-76a3-94ef-f719b67faa90".to_string(),
            token: "tok".to_string(),
            signing_key: None,
            has_session: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        });

        let rt_clone = Arc::clone(&runtime);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            run_realtime_loop_with_config(rt_clone, ports, fast_config(), cancel_rx).await;
        });

        // Drain initial connect catch-up wake.
        tokio::time::timeout(Duration::from_secs(1), runtime.wait_for_remote_sync_work())
            .await
            .expect("initial connect must wake sync engine");

        // Reconnect after pong timeout should both establish a 2nd connection and wake sync engine.
        tokio::time::timeout(Duration::from_secs(2), async {
            while connections.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("client must reconnect after pong timeout");

        tokio::time::timeout(Duration::from_secs(1), runtime.wait_for_remote_sync_work())
            .await
            .expect("reconnect must wake sync engine for catch-up");

        // Dropping cancel_tx (simulating worker natural exit) must cleanly stop the
        // realtime task and clear realtime_connected without needing abort().
        drop(cancel_tx);
        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("realtime task must exit when cancel_tx drops")
            .expect("realtime task must exit cleanly");
        assert!(!runtime.is_realtime_connected());
        server.abort();
    }

    #[tokio::test]
    async fn repeated_403_rejections_wake_engine_only_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_srv = Arc::clone(&attempts);

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((mut tcp, _)) = listener.accept().await else {
                    break;
                };
                attempts_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = tcp.read(&mut buf).await;
                let _ = tcp
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .await;
            }
        });

        let runtime = Arc::new(DeviceSyncRuntimeState::new());
        let ports = Arc::new(RealtimeTestPorts {
            base_url: Some(format!("http://{addr}")),
            device_id: "019b606a-e90b-76a3-94ef-f719b67faa90".to_string(),
            token: "tok".to_string(),
            signing_key: None,
            has_session: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        });

        let mut cfg = fast_config();
        cfg.long_backoff = Duration::from_millis(40);
        let rt_clone = Arc::clone(&runtime);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let handle = tokio::spawn(async move {
            run_realtime_loop_with_config(rt_clone, ports, cfg, cancel_rx).await;
        });

        // First 403 rejection wakes once.
        tokio::time::timeout(Duration::from_secs(1), runtime.wait_for_remote_sync_work())
            .await
            .expect("first 403 must wake once");

        // Wait for at least 3 failed attempts; no second wake may fire.
        tokio::time::timeout(Duration::from_secs(2), async {
            while attempts.load(Ordering::SeqCst) < 3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("server should observe repeated 403 retries");

        assert!(
            tokio::time::timeout(
                Duration::from_millis(80),
                runtime.wait_for_remote_sync_work()
            )
            .await
            .is_err(),
            "repeated 403 rejections must not keep waking the engine"
        );

        drop(cancel_tx);
        let _ = handle.await;
        server.abort();
    }

    #[test]
    fn superseded_backoff_grows_exponentially_up_to_cap() {
        let base = Duration::from_secs(REALTIME_SUPERSEDED_BACKOFF_SECS);
        let max = Duration::from_secs(REALTIME_MAX_BACKOFF_SECS);
        let first = compute_backoff_with_jitter(0, base, max);
        let later = compute_backoff_with_jitter(5, base, max);
        assert!(first >= base);
        assert!(later >= max);
    }
}
