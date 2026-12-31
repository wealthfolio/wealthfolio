use std::{
    collections::{BTreeMap, HashSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

use reqwest::{
    header::{HeaderName, AUTHORIZATION},
    Method,
};
use serde::{Deserialize, Serialize};
use tokio::net::lookup_host;
use url::Url;

use super::validate_addon_id;
use crate::errors::ADDON_HOST_NOT_APPROVED;
use crate::secrets::{addon_secret_service_id, legacy_addon_secret_service_id, SecretStore};

const MAX_REQUEST_BODY_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BODY_BYTES: usize = 2 * 1024 * 1024;
const REQUEST_TIMEOUT_SECS: u64 = 10;
const MAX_REQUEST_TIMEOUT_SECS: u64 = 120;

/// Operator setting listing hostnames whose addon requests may reach private-range
/// addresses. Read once at startup by the server and desktop runtimes.
pub const ADDON_NETWORK_PRIVATE_HOSTS_ENV: &str = "WF_ADDON_NETWORK_PRIVATE_HOSTS";

/// Parses the comma-separated private-host allowlist into exact, normalised hostnames.
///
/// Entries are normalised like manifest `allowedHosts`. IP literals and wildcards are
/// dropped: the exemption is granted to a name the operator trusts, never to an address
/// or a pattern.
pub fn parse_addon_network_private_hosts(raw: &str) -> HashSet<String> {
    let mut hosts = HashSet::new();
    for entry in raw.split(',') {
        let host = entry.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            continue;
        }
        // A port, user or path would be dropped by the URL parse below and
        // widen the exemption to the whole host, so such an entry is ignored.
        // (IPv6 literals contain ':' too; they are ignored either way.)
        // Inner whitespace too: the URL parse would drop a tab or newline and
        // join what's around it into another name.
        if host.contains([':', '/', '@', '?', '#', '\\']) || host.chars().any(char::is_whitespace) {
            // The entry itself stays out of the log: it may hold a credential.
            log::warn!("Ignoring an {ADDON_NETWORK_PRIVATE_HOSTS_ENV} entry: only exact hostnames are supported");
            continue;
        }
        // Requests are matched on the URL's host, which is the punycode form of
        // an internationalised name, so the entry is stored in that form too.
        // IDNA maps separators such as '。' to '.', so trailing dots go after it.
        let host = Url::parse(&format!("https://{host}/"))
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or(host)
            .trim_end_matches('.')
            .to_string();
        if host.is_empty() || parse_ip_host(&host).is_ok() || host.contains('*') {
            // The entry itself stays out of the log: it may hold a credential.
            log::warn!("Ignoring an {ADDON_NETWORK_PRIVATE_HOSTS_ENV} entry: only exact hostnames are supported");
            continue;
        }
        hosts.insert(host);
    }
    hosts
}

fn validate_addon_runtime_id(addon_id: &str) -> Result<(), String> {
    validate_addon_id(&addon_id.to_ascii_lowercase())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonNetworkAuth {
    #[serde(rename = "type")]
    pub auth_type: String,
    pub secret_key: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonNetworkRequest {
    pub url: String,
    pub method: Option<String>,
    pub headers: Option<BTreeMap<String, String>>,
    pub body: Option<String>,
    pub auth: Option<AddonNetworkAuth>,
    /// HTTP timeout through response-body completion, excluding the preceding DNS lookup.
    /// Defaults to 10 seconds; positive values are capped at 120 seconds.
    pub timeout_secs: Option<u64>,
    #[serde(skip)]
    pub injected_authorization: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonNetworkResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

pub async fn perform_addon_network_request(
    addon_id: &str,
    allowed_hosts: &[String],
    private_hosts: &HashSet<String>,
    request: AddonNetworkRequest,
) -> Result<AddonNetworkResponse, String> {
    validate_addon_runtime_id(addon_id)?;
    let timeout_secs = resolve_request_timeout_secs(request.timeout_secs)?;
    let url = validate_url(&request.url, allowed_hosts)?;
    let host = url
        .host_str()
        .ok_or_else(|| "Addon network URL must include a host".to_string())?
        .to_string();
    let resolved_addresses = resolve_allowed_addresses(&url, private_hosts).await?;
    let method = validate_method(request.method.as_deref().unwrap_or("GET"))?;
    let body = request.body.unwrap_or_default();
    if body.len() > MAX_REQUEST_BODY_BYTES {
        return Err("Addon network request body is too large".to_string());
    }

    let client = addon_network_client_builder(&host, &resolved_addresses, timeout_secs)
        .build()
        .map_err(|e| e.to_string())?;

    let mut builder = client.request(method, url);
    for (name, value) in request.headers.unwrap_or_default() {
        if is_authorization_header(&name) {
            return Err(
                "Addon network Authorization header must use request.auth.secretKey".to_string(),
            );
        }
        if is_blocked_request_header(&name) {
            continue;
        }
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("Invalid request header '{name}'"))?;
        builder = builder.header(header_name, value);
    }
    if let Some(authorization) = request.injected_authorization {
        builder = builder.header(AUTHORIZATION, authorization);
    }

    if !body.is_empty() {
        builder = builder.body(body);
    }

    let response = builder.send().await.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let mut headers = BTreeMap::new();
    for (name, value) in response.headers() {
        let name = name.as_str();
        if is_blocked_response_header(name) {
            continue;
        }
        if let Ok(value) = value.to_str() {
            headers.insert(name.to_string(), value.to_string());
        }
    }

    if response.content_length().unwrap_or_default() > MAX_RESPONSE_BODY_BYTES as u64 {
        return Err("Addon network response body is too large".to_string());
    }
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BODY_BYTES {
            return Err("Addon network response body is too large".to_string());
        }
        body.extend_from_slice(&chunk);
    }

    Ok(AddonNetworkResponse {
        status,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

pub fn resolve_addon_network_auth_header(
    addon_id: &str,
    auth: Option<&AddonNetworkAuth>,
    secret_store: &dyn SecretStore,
) -> Result<Option<String>, String> {
    validate_addon_runtime_id(addon_id)?;
    let Some(auth) = auth else {
        return Ok(None);
    };
    let scheme = match auth.auth_type.as_str() {
        "bearer" => "Bearer",
        "basic" => "Basic",
        _ => return Err("Addon network auth type is not supported".to_string()),
    };
    let service_id = addon_secret_service_id(addon_id, &auth.secret_key)?;
    let legacy_service_id = legacy_addon_secret_service_id(addon_id, &auth.secret_key)?;
    let secret = match secret_store
        .get_secret(&service_id)
        .map_err(|e| e.to_string())?
    {
        Some(secret) => secret,
        None => secret_store
            .get_secret(&legacy_service_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Addon network auth secret was not found".to_string())?,
    };
    if secret.trim().is_empty() {
        return Err("Addon network auth secret is empty".to_string());
    }
    Ok(Some(format!("{} {}", scheme, secret)))
}

fn addon_network_client_builder(
    host: &str,
    resolved_addresses: &[SocketAddr],
    timeout_secs: u64,
) -> reqwest::ClientBuilder {
    route_to_checked_addresses(
        wealthfolio_http::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs)),
        host,
        resolved_addresses,
    )
}

/// Pins `host` to the checked answers. Private answers bypass any proxy the
/// builder has, system or explicit, so nothing re-resolves the name.
fn route_to_checked_addresses(
    builder: reqwest::ClientBuilder,
    host: &str,
    resolved_addresses: &[SocketAddr],
) -> reqwest::ClientBuilder {
    apply_route(builder, host, route_for(resolved_addresses))
}

fn apply_route(
    builder: reqwest::ClientBuilder,
    host: &str,
    route: Route,
) -> reqwest::ClientBuilder {
    match route {
        Route::Direct(pinned) => builder.resolve_to_addrs(host, &pinned).no_proxy(),
        Route::Proxied(pinned) => builder.resolve_to_addrs(host, &pinned),
    }
}

/// How a request reaches its checked answers, and the addresses the name is
/// pinned to.
#[derive(Debug, PartialEq, Eq)]
enum Route {
    /// No proxy; only the private answers.
    Direct(Vec<SocketAddr>),
    /// Through any configured proxy; all the (public) answers.
    Proxied(Vec<SocketAddr>),
}

fn route_for(resolved_addresses: &[SocketAddr]) -> Route {
    if connects_directly(resolved_addresses) {
        Route::Direct(direct_addresses(resolved_addresses))
    } else {
        Route::Proxied(resolved_addresses.to_vec())
    }
}

/// The addresses a direct connection may use: only the checked private ones,
/// so a mixed answer can't take a public destination around the proxy.
fn direct_addresses(resolved_addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    resolved_addresses
        .iter()
        .copied()
        .filter(|address| is_private_range_ip(address.ip()))
        .collect()
}

/// A request a listed private host was let through for goes straight to the
/// checked address: a proxy would resolve the name itself and could connect to
/// any address, so the private-range exemption would no longer be enforced.
fn connects_directly(resolved_addresses: &[SocketAddr]) -> bool {
    resolved_addresses
        .iter()
        .any(|address| is_private_range_ip(address.ip()))
}

fn resolve_request_timeout_secs(timeout_secs: Option<u64>) -> Result<u64, String> {
    match timeout_secs {
        Some(0) => Err("Addon network timeoutSecs must be a positive integer".to_string()),
        value => Ok(value
            .unwrap_or(REQUEST_TIMEOUT_SECS)
            .min(MAX_REQUEST_TIMEOUT_SECS)),
    }
}

fn validate_url(url: &str, allowed_hosts: &[String]) -> Result<Url, String> {
    let parsed = Url::parse(url).map_err(|_| "Invalid addon network URL".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Addon network requests must use HTTPS".to_string());
    }

    if parsed.username() != "" || parsed.password().is_some() {
        return Err("Addon network URLs cannot include credentials".to_string());
    }

    // A fully qualified name's trailing dot names the same host.
    let host = parsed
        .host_str()
        .ok_or_else(|| "Addon network URL must include a host".to_string())?
        .trim_end_matches('.')
        .to_ascii_lowercase();

    if is_blocked_host(&host) {
        return Err("Addon network host is not allowed".to_string());
    }

    if !allowed_hosts
        .iter()
        .any(|allowed| host_matches_allowed(&host, allowed))
    {
        return Err(format!(
            "{ADDON_HOST_NOT_APPROVED}: Addon network host '{host}' is not approved"
        ));
    }

    Ok(parsed)
}

fn validate_method(method: &str) -> Result<Method, String> {
    match method.to_ascii_uppercase().as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        "HEAD" => Ok(Method::HEAD),
        _ => Err("Addon network method is not allowed".to_string()),
    }
}

fn host_matches_allowed(host: &str, allowed: &str) -> bool {
    let allowed = allowed.trim().trim_end_matches('.').to_ascii_lowercase();
    if let Some(suffix) = allowed.strip_prefix("*.") {
        request_form_of_host(suffix)
            .is_some_and(|suffix| host.ends_with(&format!(".{suffix}")) && host != suffix)
    } else {
        request_form_of_host(&allowed).is_some_and(|allowed| host == allowed)
    }
}

/// A declared host as a request URL carries it: an internationalised name in
/// its punycode form, without a trailing dot. `None` when the declaration is
/// more than a host (a user, port, path, query or fragment), whose parse would
/// keep only part of it: `trusted.example@other.example` must not approve
/// `other.example`.
fn request_form_of_host(name: &str) -> Option<String> {
    // Checked on the text, before the parse: it drops a default port
    // (`api.example:443`). A ':' only belongs inside a bracketed IPv6 literal.
    let ipv6_literal = name.starts_with('[') && name.ends_with(']');
    if name.contains(['@', '/', '?', '#', '\\'])
        || name.chars().any(char::is_whitespace)
        || (name.contains(':') && !ipv6_literal)
    {
        return None;
    }
    let url = Url::parse(&format!("https://{name}/")).ok()?;
    let host_only = url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    let host = url.host_str()?.trim_end_matches('.');
    (host_only && !host.is_empty()).then(|| host.to_string())
}

fn is_blocked_host(host: &str) -> bool {
    if matches!(host, "localhost" | "ip6-localhost" | "ip6-loopback")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
    {
        return true;
    }

    match parse_ip_host(host) {
        Ok(ip) => is_blocked_ip(ip),
        Err(_) => false,
    }
}

fn parse_ip_host(host: &str) -> Result<IpAddr, std::net::AddrParseError> {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    is_always_blocked_ip(ip) || is_private_range_ip(ip)
}

/// Addresses no addon request may reach, even for an operator-listed private host.
fn is_always_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.octets() == [169, 254, 169, 254]
                // Alibaba Cloud's metadata endpoint, inside the shared address
                // space a listed private host may reach.
                || ip.octets() == [100, 100, 100, 200]
                // "This network" (0.0.0.0/8), benchmarking (198.18.0.0/15) and
                // reserved (240.0.0.0/4): never a service an addon should reach.
                || a == 0
                || (a == 198 && (b & 0xfe) == 18)
                || a >= 240
        }
        // An IPv6 form that carries an IPv4 address reaches the IPv4 host, so it
        // gets the IPv4 rules.
        IpAddr::V6(ip) => match embedded_ipv4(ip) {
            Some(v4) => is_always_blocked_ip(IpAddr::V4(v4)),
            None => {
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unicast_link_local()
                    || is_ipv6_documentation(ip)
                    // AWS's IPv6 instance metadata endpoint sits inside the
                    // unique-local range a listed private host may reach.
                    || ip == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
            }
        },
    }
}

/// 2001:db8::/32 (RFC 3849) and 3fff::/20 (RFC 9637); `Ipv6Addr::is_documentation`
/// is not stable.
fn is_ipv6_documentation(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    (segments[0] == 0x2001 && segments[1] == 0x0db8)
        || (segments[0] == 0x3fff && segments[1] & 0xf000 == 0)
}

/// The IPv4 address an IPv6 form delivers to: IPv4-mapped (`::ffff:0:0/96`),
/// IPv4-compatible (`::/96`, deprecated), NAT64's well-known prefix
/// (`64:ff9b::/96`) and 6to4 (`2002::/16`).
fn embedded_ipv4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let s = ip.segments();
    let from = |high: u16, low: u16| {
        Ipv4Addr::new((high >> 8) as u8, high as u8, (low >> 8) as u8, low as u8)
    };
    let compatible = s[..6] == [0; 6] && !ip.is_loopback() && !ip.is_unspecified();
    let nat64 = s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4];
    // SIIT's IPv4-translated form, `::ffff:0:a.b.c.d`.
    let translated = s[..4] == [0; 4] && s[4] == 0xffff && s[5] == 0;
    if compatible || nat64 || translated {
        Some(from(s[6], s[7]))
    } else if s[0] == 0x2002 {
        Some(from(s[1], s[2]))
    } else {
        None
    }
}

/// LAN ranges, reachable only through hosts listed in `WF_ADDON_NETWORK_PRIVATE_HOSTS`:
/// RFC 1918, shared address space (100.64.0.0/10, used by carrier NAT and
/// overlay VPNs), IPv6 unique-local and the deprecated site-local `fec0::/10`.
fn is_private_range_ip(ip: IpAddr) -> bool {
    let private_v4 = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        ip.is_private() || (a == 100 && (b & 0xc0) == 64)
    };
    match ip {
        IpAddr::V4(ip) => private_v4(ip),
        IpAddr::V6(ip) => match embedded_ipv4(ip) {
            Some(v4) => private_v4(v4),
            None => ip.is_unique_local() || (ip.segments()[0] & 0xffc0) == 0xfec0,
        },
    }
}

/// Resolves a host with no private-host exemption, for callers outside the addon
/// network settings (public price feeds).
pub(crate) async fn resolve_public_addresses(url: &Url) -> Result<Vec<SocketAddr>, String> {
    resolve_allowed_addresses(url, &HashSet::new()).await
}

async fn resolve_allowed_addresses(
    url: &Url,
    private_hosts: &HashSet<String>,
) -> Result<Vec<SocketAddr>, String> {
    let host = url
        .host_str()
        .ok_or_else(|| "Addon network URL must include a host".to_string())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "Addon network URL must include a port".to_string())?;

    if let Ok(ip) = parse_ip_host(host) {
        if is_blocked_ip(ip) {
            return Err("Addon network host resolves to a private address".to_string());
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let addresses = lookup_host((host, port))
        .await
        .map_err(|_| "Addon network host could not be resolved".to_string())?;

    // The exemption follows the requested name, never the resolved address.
    let private_host_allowed =
        private_hosts.contains(&host.trim_end_matches('.').to_ascii_lowercase());
    check_resolved_addresses(addresses, private_host_allowed)
}

fn check_resolved_addresses(
    addresses: impl IntoIterator<Item = SocketAddr>,
    private_host_allowed: bool,
) -> Result<Vec<SocketAddr>, String> {
    let mut resolved = Vec::new();
    for address in addresses {
        let ip = address.ip();
        if is_always_blocked_ip(ip) || (!private_host_allowed && is_private_range_ip(ip)) {
            return Err("Addon network host resolves to a private address".to_string());
        }
        resolved.push(address);
    }

    if resolved.is_empty() {
        return Err("Addon network host could not be resolved".to_string());
    }

    Ok(resolved)
}

pub(crate) fn is_blocked_request_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "content-length"
            | "cookie"
            | "host"
            | "origin"
            | "proxy-authorization"
            | "referer"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn is_authorization_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
}

fn is_blocked_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "set-cookie" | "set-cookie2" | "transfer-encoding"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Result;
    use std::collections::BTreeMap;

    struct TestSecretStore {
        secrets: BTreeMap<String, String>,
    }

    impl SecretStore for TestSecretStore {
        fn set_secret(&self, _service: &str, _secret: &str) -> Result<()> {
            Ok(())
        }

        fn get_secret(&self, service: &str) -> Result<Option<String>> {
            Ok(self.secrets.get(service).cloned())
        }

        fn delete_secret(&self, _service: &str) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn resolves_request_timeout() {
        for (requested, expected) in [
            (None, 10),
            (Some(1), 1),
            (Some(30), 30),
            (Some(120), 120),
            (Some(121), 120),
            (Some(u64::MAX), 120),
        ] {
            assert_eq!(resolve_request_timeout_secs(requested).unwrap(), expected);
        }
        assert!(resolve_request_timeout_secs(Some(0)).is_err());
    }

    #[test]
    fn deserializes_request_timeout() {
        let request: AddonNetworkRequest = serde_json::from_value(serde_json::json!({
            "url": "https://api.example.com/v1"
        }))
        .unwrap();
        assert_eq!(request.timeout_secs, None);

        let request: AddonNetworkRequest = serde_json::from_value(serde_json::json!({
            "url": "https://api.example.com/v1", "timeoutSecs": 30
        }))
        .unwrap();
        assert_eq!(request.timeout_secs, Some(30));
        assert_eq!(serde_json::to_value(request).unwrap()["timeoutSecs"], 30);

        for invalid in [
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!("30"),
        ] {
            assert!(
                serde_json::from_value::<AddonNetworkRequest>(serde_json::json!({
                    "url": "https://api.example.com/v1", "timeoutSecs": invalid
                }))
                .is_err()
            );
        }
    }

    #[tokio::test]
    async fn rejects_zero_timeout_before_resolving_host() {
        let request = serde_json::from_value(serde_json::json!({
            "url": "https://api.example.invalid/v1", "timeoutSecs": 0
        }))
        .unwrap();
        assert_eq!(
            perform_addon_network_request(
                "example-addon",
                &["api.example.invalid".into()],
                &HashSet::new(),
                request
            )
            .await
            .unwrap_err(),
            "Addon network timeoutSecs must be a positive integer"
        );
    }

    #[tokio::test]
    async fn timeout_override_allows_a_body_slower_than_the_default() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.unwrap();
                connections.spawn(async move {
                    let mut request = [0; 1024];
                    let mut received = 0;
                    while !request[..received]
                        .windows(4)
                        .any(|bytes| bytes == b"\r\n\r\n")
                    {
                        let count = socket.read(&mut request[received..]).await.unwrap();
                        assert!(count > 0, "expected complete request headers");
                        received += count;
                    }
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n",
                        )
                        .await
                        .unwrap();
                    tokio::time::sleep(Duration::from_secs(REQUEST_TIMEOUT_SECS + 1)).await;
                    // The default-timeout client will already have disconnected.
                    let _ = socket.write_all(b"ok").await;
                });
            }
            while let Some(result) = connections.join_next().await {
                result.unwrap();
            }
        });
        let fetch_body = |timeout| async move {
            // Exercise the production client configuration with a local transport fixture.
            // Public URL/IP validation remains enforced by perform_addon_network_request.
            addon_network_client_builder(
                "127.0.0.1",
                &[address],
                resolve_request_timeout_secs(timeout).unwrap(),
            )
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://{address}"))
            .send()
            .await?
            .text()
            .await
        };
        let (default_result, override_result) =
            tokio::join!(fetch_body(None), fetch_body(Some(30)));
        assert!(default_result.unwrap_err().is_timeout());
        assert_eq!(override_result.unwrap(), "ok");
        server.await.unwrap();
    }

    #[test]
    fn validates_allowed_hosts() {
        assert!(validate_url("https://api.example.com/v1", &["api.example.com".into()]).is_ok());
        assert!(validate_url("https://x.example.com/v1", &["*.example.com".into()]).is_ok());
        assert!(validate_url("https://example.com/v1", &["*.example.com".into()]).is_err());
        assert!(validate_url("http://api.example.com/v1", &["api.example.com".into()]).is_err());
        assert!(validate_url("https://127.0.0.1/v1", &["127.0.0.1".into()]).is_err());
        assert!(validate_url("https://[::1]/v1", &["::1".into()]).is_err());
        assert!(validate_url("https://localhost/v1", &["localhost".into()]).is_err());
    }

    #[test]
    fn an_unapproved_host_is_refused_with_its_public_code() {
        let error =
            validate_url("https://api.example.com/v1", &["other.example.com".into()]).unwrap_err();
        let public = crate::errors::PublicError::from_control_message(&error).unwrap();
        assert_eq!(public.error_code, ADDON_HOST_NOT_APPROVED);
        assert!(!public.message.contains("api.example.com"));

        // A blocked host keeps its own refusal: approving it cannot help.
        let blocked = validate_url("https://localhost/v1", &[]).unwrap_err();
        assert!(crate::errors::PublicError::from_control_message(&blocked).is_none());
    }

    #[test]
    fn blocks_private_and_metadata_addresses() {
        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("10.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("::1".parse().unwrap()));
        assert!(is_blocked_ip("fd00::1".parse().unwrap()));
        assert!(!is_blocked_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_blocked_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    fn answers(ips: &[&str]) -> Vec<SocketAddr> {
        ips.iter()
            .map(|ip| SocketAddr::new(ip.parse().unwrap(), 443))
            .collect()
    }

    fn private_request(url: &str) -> AddonNetworkRequest {
        serde_json::from_value(serde_json::json!({ "url": url })).unwrap()
    }

    #[test]
    fn splits_blocked_addresses_into_always_and_private_ranges() {
        for ip in [
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.10",
            "fd00::1",
            "::ffff:192.168.1.10",
            "100.64.0.1",
            "100.127.255.254",
            "fec0::1",
            "64:ff9b::a00:1",
            "2002:c0a8:10a::",
            "::ffff:0:a00:1",
        ] {
            let ip = ip.parse().unwrap();
            assert!(is_private_range_ip(ip) && !is_always_blocked_ip(ip), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "169.254.1.1",
            "0.0.0.0",
            "255.255.255.255",
            "192.0.2.1",
            "::1",
            "::",
            "fe80::1",
            "2001:db8::1",
            "3fff::1",
            "3fff:fff::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "0.1.2.3",
            "198.18.0.1",
            "198.19.255.254",
            "240.0.0.1",
            // IPv6 forms that deliver to a blocked IPv4 address.
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00:1::",
            "::7f00:1",
            "::ffff:0:7f00:1",
        ] {
            let ip = ip.parse().unwrap();
            assert!(is_always_blocked_ip(ip) && !is_private_range_ip(ip), "{ip}");
        }
        // Unique-local, but a metadata endpoint: blocked even for a listed host.
        assert!(is_always_blocked_ip("fd00:ec2::254".parse().unwrap()));
        // In the shared address space, but Alibaba Cloud's metadata endpoint.
        assert!(is_always_blocked_ip("100.100.100.200".parse().unwrap()));
        assert!(check_resolved_addresses(answers(&["100.100.100.200"]), true).is_err());
        for ip in [
            "8.8.8.8",
            "2606:4700:4700::1111",
            "3fff:1000::1",
            "100.128.0.1",
            "198.20.0.1",
            "64:ff9b::808:808",
        ] {
            let ip = ip.parse().unwrap();
            assert!(
                !is_always_blocked_ip(ip) && !is_private_range_ip(ip),
                "{ip}"
            );
        }
    }

    #[test]
    fn rejects_unlisted_host_resolving_to_private_address() {
        assert_eq!(
            check_resolved_addresses(answers(&["192.168.10.200"]), false).unwrap_err(),
            "Addon network host resolves to a private address"
        );
        assert!(check_resolved_addresses(answers(&["8.8.8.8"]), false).is_ok());
    }

    #[test]
    fn allows_listed_host_resolving_to_private_ranges() {
        for ip in ["192.168.10.200", "10.1.2.3", "172.16.0.5", "fd00::1"] {
            assert_eq!(
                check_resolved_addresses(answers(&[ip]), true).unwrap(),
                answers(&[ip])
            );
        }
    }

    #[test]
    fn rejects_listed_host_resolving_to_always_blocked_addresses() {
        for ip in [
            "127.0.0.1",
            "::1",
            "169.254.169.254",
            "fe80::1",
            "fd00:ec2::254",
        ] {
            assert_eq!(
                check_resolved_addresses(answers(&[ip]), true).unwrap_err(),
                "Addon network host resolves to a private address"
            );
        }
    }

    #[test]
    fn rejects_listed_host_with_mixed_private_and_loopback_answers() {
        assert!(check_resolved_addresses(answers(&["192.168.10.200", "127.0.0.1"]), true).is_err());
        assert!(check_resolved_addresses(answers(&["127.0.0.1", "192.168.10.200"]), true).is_err());
    }

    #[test]
    fn parses_private_hosts_like_allowed_hosts() {
        let hosts = parse_addon_network_private_hosts(
            " Bank-Broker.Home.Example. ,, other.lan.example ,192.168.1.10,[fd00::1],fd00::2,*.lan.example",
        );
        assert_eq!(
            hosts,
            HashSet::from([
                "bank-broker.home.example".to_string(),
                "other.lan.example".to_string(),
            ])
        );
        assert!(parse_addon_network_private_hosts("").is_empty());
        assert!(parse_addon_network_private_hosts(" , ").is_empty());
    }

    #[test]
    fn approves_hosts_in_the_form_requests_carry() {
        let allowed = vec![
            "Bücher.Example".to_string(),
            "*.wörter.example".to_string(),
            "api.example.com".to_string(),
        ];
        for url in [
            "https://bücher.example/books",
            "https://a.wörter.example/",
            // A fully qualified name with its trailing dot is the same host.
            "https://api.example.com./v1",
        ] {
            assert!(validate_url(url, &allowed).is_ok(), "{url}");
        }
        assert!(validate_url("https://wörter.example/", &allowed).is_err());
        assert!(validate_url("https://other.example/", &allowed).is_err());
        // A declaration with URL parts approves nothing, not the part a URL
        // parse would keep.
        let with_parts = vec![
            "trusted.example@other.example".to_string(),
            "*.trusted.example@other.example".to_string(),
            "api.example:8443".to_string(),
            // The default port, which a URL parse drops.
            "api.example:443".to_string(),
            "api.example/v1".to_string(),
            "api.example?x".to_string(),
            "api.example#x".to_string(),
        ];
        for url in [
            "https://other.example/",
            "https://a.other.example/",
            "https://api.example/",
        ] {
            assert!(validate_url(url, &with_parts).is_err(), "{url}");
        }
        // The trailing dot doesn't get around the local-name block either.
        assert!(validate_url("https://localhost./", &["localhost".to_string()]).is_err());
    }

    #[test]
    fn ignores_private_host_entries_with_url_parts() {
        let hosts = parse_addon_network_private_hosts(
            "broker.lan.example:8443,user@broker.lan.example,broker.lan.example/api,ok.lan.example",
        );
        assert_eq!(hosts, HashSet::from(["ok.lan.example".to_string()]));
    }

    #[test]
    fn ignores_private_host_entries_with_inner_whitespace() {
        // Surrounding whitespace is trimmed; inside a name it would be dropped
        // by the URL parse, joining the parts into another host.
        let hosts = parse_addon_network_private_hosts(
            "broker.\nlan.example,broker.\tlan.example,broker.\rlan.example, ok.lan.example \n",
        );
        assert_eq!(hosts, HashSet::from(["ok.lan.example".to_string()]));
    }

    #[test]
    fn strips_a_trailing_separator_left_by_idna() {
        assert_eq!(
            parse_addon_network_private_hosts("Bücher.Example。"),
            HashSet::from(["xn--bcher-kva.example".to_string()])
        );
    }

    #[test]
    fn stores_internationalised_private_hosts_as_the_request_host() {
        let hosts = parse_addon_network_private_hosts("Bücher.Example");
        let request = Url::parse("https://bücher.example/api").unwrap();
        assert_eq!(hosts, HashSet::from(["xn--bcher-kva.example".to_string()]));
        assert!(hosts.contains(request.host_str().unwrap()));
    }

    #[test]
    fn listed_private_answers_bypass_the_proxy() {
        assert!(connects_directly(&answers(&["192.168.10.200"])));
        assert!(connects_directly(&answers(&["8.8.8.8", "fd00::1"])));
        assert!(!connects_directly(&answers(&["8.8.8.8"])));
        // A mixed answer connects directly only to its private addresses.
        assert_eq!(
            direct_addresses(&answers(&["8.8.8.8", "192.168.10.200", "fd00::1"])),
            answers(&["192.168.10.200", "fd00::1"])
        );
    }

    #[tokio::test]
    async fn a_direct_route_connects_to_its_pinned_address_and_skips_the_proxy() {
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = target.local_addr().unwrap().port();
        // The name has no DNS record: only the pin can take the request there.
        let client = apply_route(
            reqwest::Client::builder()
                .proxy(
                    reqwest::Proxy::all(format!("http://{}", proxy.local_addr().unwrap())).unwrap(),
                )
                .timeout(Duration::from_secs(5)),
            "broker.lan.example",
            Route::Direct(vec![target.local_addr().unwrap()]),
        )
        .build()
        .unwrap();
        let request = tokio::spawn(async move {
            let _ = client
                .get(format!("http://broker.lan.example:{port}/"))
                .send()
                .await;
        });
        assert!(
            tokio::time::timeout(Duration::from_secs(5), target.accept())
                .await
                .is_ok()
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(200), proxy.accept())
                .await
                .is_err()
        );
        request.abort();

        // Proxied, the same pin goes through the proxy instead.
        let client = apply_route(
            reqwest::Client::builder()
                .proxy(
                    reqwest::Proxy::all(format!("http://{}", proxy.local_addr().unwrap())).unwrap(),
                )
                .timeout(Duration::from_secs(5)),
            "broker.lan.example",
            Route::Proxied(vec![target.local_addr().unwrap()]),
        )
        .build()
        .unwrap();
        let request = tokio::spawn(async move {
            let _ = client
                .get(format!("http://broker.lan.example:{port}/"))
                .send()
                .await;
        });
        assert!(tokio::time::timeout(Duration::from_secs(5), proxy.accept())
            .await
            .is_ok());
        request.abort();
    }

    #[tokio::test]
    async fn a_configured_proxy_gets_public_answers_but_never_private_ones() {
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
        // The proxy is configured before routing, as a system proxy would be.
        let client = |checked: Vec<SocketAddr>| {
            route_to_checked_addresses(
                reqwest::Client::builder()
                    .proxy(reqwest::Proxy::all(&proxy_url).unwrap())
                    .timeout(Duration::from_millis(300)),
                "broker.lan.example",
                &checked,
            )
            .build()
            .unwrap()
        };

        // A private answer is dialled directly (unreachable here); the proxy
        // never sees a connection.
        let _ = client(answers(&["10.255.255.1"]))
            .get("https://broker.lan.example/")
            .send()
            .await;
        assert!(
            tokio::time::timeout(Duration::from_millis(200), proxy.accept())
                .await
                .is_err()
        );

        // So is a mixed answer, and only to its private address: neither the
        // proxy nor the public address is used.
        let _ = client(answers(&["203.0.113.10", "10.255.255.1"]))
            .get("https://broker.lan.example/")
            .send()
            .await;
        assert!(
            tokio::time::timeout(Duration::from_millis(200), proxy.accept())
                .await
                .is_err()
        );
        // The other answer of a mixed pair is never dialled: a loopback
        // listener stands in for it (routing only tells private from not).
        let decoy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let decoy_addr = decoy.local_addr().unwrap();
        let mixed = vec![
            decoy_addr,
            SocketAddr::new("10.255.255.1".parse().unwrap(), decoy_addr.port()),
        ];
        let _ = client(mixed)
            .get(format!("http://broker.lan.example:{}/", decoy_addr.port()))
            .send()
            .await;
        assert!(
            tokio::time::timeout(Duration::from_millis(200), decoy.accept())
                .await
                .is_err()
        );
        // The route the client was built with: proxy off, the name pinned to
        // the private answer alone; an all-public answer keeps every address.
        assert_eq!(
            route_for(&answers(&["203.0.113.10", "10.255.255.1"])),
            Route::Direct(answers(&["10.255.255.1"]))
        );
        assert_eq!(
            route_for(&answers(&["203.0.113.10", "203.0.113.11"])),
            Route::Proxied(answers(&["203.0.113.10", "203.0.113.11"]))
        );

        // A public answer keeps the proxy.
        let public = client(answers(&["203.0.113.10"]));
        let request = tokio::spawn(async move {
            let _ = public.get("https://broker.lan.example/").send().await;
        });
        assert!(tokio::time::timeout(Duration::from_secs(5), proxy.accept())
            .await
            .is_ok());
        request.abort();
    }

    #[tokio::test]
    async fn ignores_ip_literals_in_private_hosts() {
        let private_hosts = parse_addon_network_private_hosts("192.168.1.10");
        let url = Url::parse("https://192.168.1.10/health").unwrap();
        assert_eq!(
            resolve_allowed_addresses(&url, &private_hosts)
                .await
                .unwrap_err(),
            "Addon network host resolves to a private address"
        );
        assert_eq!(
            perform_addon_network_request(
                "example-addon",
                &["192.168.1.10".into()],
                &private_hosts,
                private_request("https://192.168.1.10/health"),
            )
            .await
            .unwrap_err(),
            "Addon network host is not allowed"
        );
    }

    #[tokio::test]
    async fn listed_private_host_still_requires_approval_and_https() {
        let private_hosts = parse_addon_network_private_hosts("bank-broker.home.example");
        assert_eq!(
            perform_addon_network_request(
                "example-addon",
                &["api.example.com".into()],
                &private_hosts,
                private_request("https://bank-broker.home.example/health"),
            )
            .await
            .unwrap_err(),
            format!("{ADDON_HOST_NOT_APPROVED}: Addon network host 'bank-broker.home.example' is not approved")
        );
        assert_eq!(
            perform_addon_network_request(
                "example-addon",
                &["bank-broker.home.example".into()],
                &private_hosts,
                private_request("http://bank-broker.home.example/health"),
            )
            .await
            .unwrap_err(),
            "Addon network requests must use HTTPS"
        );
    }

    #[test]
    fn unset_or_empty_private_hosts_block_every_private_address() {
        for raw in [None, Some(""), Some("  ")] {
            let private_hosts = raw
                .map(parse_addon_network_private_hosts)
                .unwrap_or_default();
            assert!(private_hosts.is_empty());
            for ip in [
                "192.168.10.200",
                "10.1.2.3",
                "172.16.0.5",
                "fd00::1",
                "127.0.0.1",
            ] {
                let ip: IpAddr = ip.parse().unwrap();
                assert_eq!(
                    check_resolved_addresses(answers(&[&ip.to_string()]), false).is_err(),
                    is_blocked_ip(ip)
                );
            }
        }
    }

    #[test]
    fn resolves_bearer_auth_from_addon_scoped_secret() {
        let store = TestSecretStore {
            secrets: BTreeMap::from([(
                "addon:example-addon:api-token".to_string(),
                "secret-token".to_string(),
            )]),
        };
        let header = resolve_addon_network_auth_header(
            "example-addon",
            Some(&AddonNetworkAuth {
                auth_type: "bearer".to_string(),
                secret_key: "api-token".to_string(),
            }),
            &store,
        )
        .unwrap();

        assert_eq!(header, Some("Bearer secret-token".to_string()));
    }

    #[test]
    fn resolves_bearer_auth_from_legacy_addon_secret() {
        let store = TestSecretStore {
            secrets: BTreeMap::from([(
                "addon_example-addon_apitoken".to_string(),
                "legacy-token".to_string(),
            )]),
        };
        let header = resolve_addon_network_auth_header(
            "example-addon",
            Some(&AddonNetworkAuth {
                auth_type: "bearer".to_string(),
                secret_key: "ApiToken".to_string(),
            }),
            &store,
        )
        .unwrap();

        assert_eq!(header, Some("Bearer legacy-token".to_string()));
    }

    #[test]
    fn resolves_basic_auth_from_addon_scoped_secret() {
        let store = TestSecretStore {
            secrets: BTreeMap::from([(
                "addon:example-addon:simplefin-access".to_string(),
                "dXNlcjpwYXNz".to_string(),
            )]),
        };
        let header = resolve_addon_network_auth_header(
            "example-addon",
            Some(&AddonNetworkAuth {
                auth_type: "basic".to_string(),
                secret_key: "simplefin-access".to_string(),
            }),
            &store,
        )
        .unwrap();

        assert_eq!(header, Some("Basic dXNlcjpwYXNz".to_string()));
    }

    #[test]
    fn rejects_invalid_network_auth_requests() {
        let store = TestSecretStore {
            secrets: BTreeMap::new(),
        };

        assert!(resolve_addon_network_auth_header(
            "example-addon",
            Some(&AddonNetworkAuth {
                auth_type: "digest".to_string(),
                secret_key: "api-token".to_string(),
            }),
            &store,
        )
        .is_err());
        assert!(resolve_addon_network_auth_header(
            "example-addon",
            Some(&AddonNetworkAuth {
                auth_type: "bearer".to_string(),
                secret_key: "ApiToken".to_string(),
            }),
            &store,
        )
        .is_err());
    }

    #[test]
    fn recognizes_raw_authorization_headers() {
        assert!(is_authorization_header("Authorization"));
        assert!(is_authorization_header("authorization"));
        assert!(!is_authorization_header("X-Authorization"));
    }
}
