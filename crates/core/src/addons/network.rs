use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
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
const MAX_ROOT_CERTIFICATES: usize = 8;
const MAX_ROOT_CERTIFICATE_PEM_BYTES: usize = 16 * 1024;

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

/// Parses the PEM CA certificates of a manifest's `network.rootCertificates`,
/// one certificate per entry.
pub fn parse_root_certificates(pems: &[String]) -> Result<Vec<reqwest::Certificate>, String> {
    if pems.len() > MAX_ROOT_CERTIFICATES {
        return Err(format!(
            "Addon network may declare at most {MAX_ROOT_CERTIFICATES} root certificates"
        ));
    }
    pems.iter()
        .map(|pem| {
            if pem.len() > MAX_ROOT_CERTIFICATE_PEM_BYTES {
                return Err(format!(
                    "Addon network root certificate exceeds {} KiB",
                    MAX_ROOT_CERTIFICATE_PEM_BYTES / 1024
                ));
            }
            let mut certificates = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .map_err(|_| "Addon network root certificate is not valid PEM".to_string())?;
            match (certificates.pop(), certificates.is_empty()) {
                (Some(certificate), true) => Ok(certificate),
                _ => Err(
                    "Addon network root certificate must contain exactly one certificate"
                        .to_string(),
                ),
            }
        })
        .collect()
}

/// Checks a manifest's `network.rootCertificates` before the manifest is
/// accepted. PEM parsing does not decode the certificate inside, so the roots
/// are also loaded into a trust store: a declared root the store rejects would
/// otherwise make every brokered request of the addon fail.
pub fn validate_root_certificates(pems: &[String]) -> Result<(), String> {
    let certificates = parse_root_certificates(pems)?;
    if certificates.is_empty() {
        return Ok(());
    }
    wealthfolio_http::client_builder()
        .tls_certs_merge(certificates)
        .build()
        .map(drop)
        .map_err(|_| "Addon network root certificate is not a valid certificate".to_string())
}

pub async fn perform_addon_network_request(
    addon_id: &str,
    allowed_hosts: &[String],
    root_certificates: &[String],
    request: AddonNetworkRequest,
) -> Result<AddonNetworkResponse, String> {
    validate_addon_runtime_id(addon_id)?;
    let timeout_secs = resolve_request_timeout_secs(request.timeout_secs)?;
    let url = validate_url(&request.url, allowed_hosts)?;
    let root_certificates = parse_root_certificates(root_certificates)?;
    let host = url
        .host_str()
        .ok_or_else(|| "Addon network URL must include a host".to_string())?
        .to_string();
    let resolved_addresses = resolve_public_addresses(&url).await?;
    let method = validate_method(request.method.as_deref().unwrap_or("GET"))?;
    let body = request.body.unwrap_or_default();
    if body.len() > MAX_REQUEST_BODY_BYTES {
        return Err("Addon network request body is too large".to_string());
    }

    let client =
        addon_network_client_builder(&host, &resolved_addresses, timeout_secs, root_certificates)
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
    root_certificates: Vec<reqwest::Certificate>,
) -> reqwest::ClientBuilder {
    // Merging keeps hostname and chain verification; the addon's roots only
    // add trust anchors on top of the bundled ones.
    wealthfolio_http::client_builder()
        .tls_certs_merge(root_certificates)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout_secs))
        .resolve_to_addrs(host, resolved_addresses)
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

    let host = parsed
        .host_str()
        .ok_or_else(|| "Addon network URL must include a host".to_string())?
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
        host.ends_with(&format!(".{suffix}")) && host != suffix
    } else {
        host == allowed
    }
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
    match ip {
        IpAddr::V4(ip) => {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_unspecified()
                || ip.octets() == [169, 254, 169, 254]
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
        }
    }
}

pub(crate) async fn resolve_public_addresses(url: &Url) -> Result<Vec<SocketAddr>, String> {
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

    let mut resolved = Vec::new();
    for address in addresses {
        if is_blocked_ip(address.ip()) {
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

/// A self-signed P-256 CA, valid until 2126, whose key was discarded.
#[cfg(test)]
pub(crate) const TEST_ROOT_CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBqTCCAU+gAwIBAgIUVRLROslK+vSJNYW5kVu6NEcQTQAwCgYIKoZIzj0EAwIw
KTEnMCUGA1UEAwweV2VhbHRoZm9saW8gQWRkb24gVGVzdCBSb290IENBMCAXDTI2
MTIyMTA2MjYyNFoYDzIxMjYxMTI3MDYyNjI0WjApMScwJQYDVQQDDB5XZWFsdGhm
b2xpbyBBZGRvbiBUZXN0IFJvb3QgQ0EwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNC
AATi/FhTzebPRnHbws0VMIkYNitDyUFWFAXSZmh1/UDTbcurqbKabA7ptgX6RosB
CmLP+QE92A9GvLvYMZYwCXdwo1MwUTAdBgNVHQ4EFgQUxbysGFVj9C1SjkncBzCy
e53bOu4wHwYDVR0jBBgwFoAUxbysGFVj9C1SjkncBzCye53bOu4wDwYDVR0TAQH/
BAUwAwEB/zAKBggqhkjOPQQDAgNIADBFAiEA5+fnG8U1HBiAq0dWcqrtcb5vGYrN
dCFU/aP2QwCZmoECIEg4JNe6ZIHI4S8NzADXB90/rOVcwytZRB4fWXdCLHlL
-----END CERTIFICATE-----
";

/// Valid PEM armor around bytes that are not a certificate.
#[cfg(test)]
pub(crate) const MALFORMED_CERTIFICATE_PEM: &str =
    "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";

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
                &[],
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
                Vec::new(),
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
    fn parses_one_root_certificate_per_entry() {
        assert_eq!(
            parse_root_certificates(&[TEST_ROOT_CA_PEM.into()])
                .unwrap()
                .len(),
            1
        );
        assert!(parse_root_certificates(&[]).unwrap().is_empty());

        for invalid in [
            String::new(),
            "not a certificate".to_string(),
            TEST_ROOT_CA_PEM.repeat(2),
            "-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----\n".to_string(),
            format!("{TEST_ROOT_CA_PEM}{}", "\n".repeat(16 * 1024)),
        ] {
            assert!(
                parse_root_certificates(std::slice::from_ref(&invalid)).is_err(),
                "{invalid:?} must be refused"
            );
        }
        assert!(parse_root_certificates(&vec![TEST_ROOT_CA_PEM.into(); 9]).is_err());
    }

    #[test]
    fn declared_root_certificates_reach_the_client() {
        let build = |pem: &str| {
            addon_network_client_builder(
                "api.example.com",
                &[],
                REQUEST_TIMEOUT_SECS,
                parse_root_certificates(&[pem.into()]).unwrap(),
            )
            .no_proxy()
            .build()
        };
        build(TEST_ROOT_CA_PEM).unwrap();
        // Valid PEM armor around a malformed certificate passes parsing; the
        // client's trust store rejects it, so declared roots are installed.
        assert!(build(MALFORMED_CERTIFICATE_PEM).is_err());
    }

    #[test]
    fn validation_rejects_a_certificate_the_trust_store_refuses() {
        validate_root_certificates(&[]).unwrap();
        validate_root_certificates(&[TEST_ROOT_CA_PEM.into()]).unwrap();
        assert_eq!(
            validate_root_certificates(&[MALFORMED_CERTIFICATE_PEM.into()]).unwrap_err(),
            "Addon network root certificate is not a valid certificate"
        );
        assert!(validate_root_certificates(&[
            TEST_ROOT_CA_PEM.into(),
            MALFORMED_CERTIFICATE_PEM.into()
        ])
        .is_err());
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
