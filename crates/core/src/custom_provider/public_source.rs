//! Outbound policy for sources configured through MCP. It is applied again to
//! the expanded URL before every request, including background quote refreshes.

use std::{net::IpAddr, time::Duration};

use reqwest::{header::HeaderName, Client};
use url::Url;
use uuid::Uuid;

use crate::{
    addons::network::{is_blocked_request_header, resolve_public_addresses},
    errors::{Error, Result, ValidationError},
};

use super::model::{
    CUSTOM_PROVIDER_SECRET_PREFIX, CUSTOM_PROVIDER_USER_AGENT, SECRET_REFERENCE_PREFIX,
};

fn invalid(message: &str) -> Error {
    ValidationError::InvalidInput(message.into()).into()
}

/// Validate a public source template without making a network request.
pub fn validate_public_source_url(url: &str) -> Result<()> {
    public_url(url).map(|_| ())
}

fn public_url(url: &str) -> Result<Url> {
    let authority = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .filter(|authority| !authority.contains(['{', '}', '\\', '@']));
    let parsed = Url::parse(url).map_err(|_| invalid("Enter a public HTTPS feed URL"))?;
    if authority.is_none()
        || parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(invalid(
            "Feed URLs must use HTTPS with a fixed host and without credentials",
        ));
    }
    match parsed.host() {
        Some(url::Host::Domain(host))
            if host.trim_end_matches('.').contains('.')
                && !host.trim_end_matches('.').ends_with(".localhost")
                && !host.trim_end_matches('.').ends_with(".local") =>
        {
            Ok(parsed)
        }
        Some(url::Host::Ipv4(ip)) if public_ip(ip.into()) => Ok(parsed),
        Some(url::Host::Ipv6(ip)) if public_ip(ip.into()) => Ok(parsed),
        _ => Err(invalid("The feed host must be public")),
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(
                    (a, b, c),
                    (0, _, _)
                        | (100, 64..=127, _)
                        | (192, 0, 0)
                        | (192, 88, 99)
                        | (198, 18..=19, _)
                        | (224..=255, _, _)
                        | (168, 63, 129)
                )
        }
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            (0x2000..0x4000).contains(&first)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x01ff | 0x0db8) | (0x2002 | 0x3fff, _)
                )
        }
    }
}

/// Build a direct client pinned to the same public addresses we validated.
/// Redirects must be configured at the final URL, so no unchecked hop is sent.
pub(crate) async fn client(url: &str) -> Result<Client> {
    let url = public_url(url)?;
    let host = url
        .host_str()
        .ok_or_else(|| invalid("The feed host must be public"))?;
    let addresses = tokio::time::timeout(Duration::from_secs(5), resolve_public_addresses(&url))
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .filter(|addresses| addresses.iter().all(|address| public_ip(address.ip())))
        .ok_or_else(|| invalid("The feed host must resolve to public addresses"))?;
    wealthfolio_http::client_builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .user_agent(CUSTOM_PROVIDER_USER_AGENT)
        .resolve_to_addrs(host, &addresses)
        .build()
        .map_err(|_| Error::Unexpected("Could not initialize the public feed client".into()))
}

/// Reserve a provider-specific reference without taking a secret as input.
pub fn public_source_credential(header: &str) -> Result<String> {
    let header = HeaderName::from_bytes(header.as_bytes())
        .map_err(|_| invalid("Enter a valid API key header name"))?;
    if is_blocked_request_header(header.as_str()) {
        return Err(invalid("This header cannot be used for a feed credential"));
    }
    let key = format!(
        "{SECRET_REFERENCE_PREFIX}{CUSTOM_PROVIDER_SECRET_PREFIX}{}",
        Uuid::new_v4()
    );
    Ok(serde_json::json!({ header.as_str(): key }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_source_urls_allow_path_templates_and_reject_nonpublic_origins() {
        for url in [
            "https://example.com/{SYMBOL}?to={TO}",
            "https://1.1.1.1/quotes",
        ] {
            assert!(validate_public_source_url(url).is_ok(), "{url}");
        }
        for url in [
            "https://localhost",
            "https://internal.local",
            "https://127.0.0.1/quotes",
            "https://169.254.169.254",
            "https://100.64.0.1",
            "https://[::ffff:127.0.0.1]",
            "https://[2002:7f00:1::]",
            "https://user:password@example.com",
            "https://{SYMBOL}.example.com/feed",
            "http://example.com/feed",
        ] {
            assert!(validate_public_source_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn credential_placeholder_is_unique_and_rejects_request_control_headers() {
        let first = public_source_credential("Authorization").unwrap();
        assert!(first.contains("__SECRET__custom-provider-key:"));
        assert_ne!(first, public_source_credential("Authorization").unwrap());
        assert!(public_source_credential("Host").is_err());
    }
}
