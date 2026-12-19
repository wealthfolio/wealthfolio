//! Routing of `wealthfolio://` deep links.
//!
//! Connect sign-in callbacks (`wealthfolio://auth/`) are captured for the
//! profile flow and broadcast in `deep-link-received`, as before. Addon
//! sign-in callbacks (`wealthfolio://addon/`) carry an authorization code, so
//! they never join that broadcast: they go to the main window only, where the
//! addon host checks them against the flow the addon started and delivers them
//! to that addon alone. They are never logged.

use serde::Serialize;
use tauri::Url;
use wealthfolio_core::profiles::ProfileSessions;

/// Event that carries an addon sign-in callback to the main window.
pub const ADDON_REDIRECT_EVENT: &str = "addon-redirect-received";

/// Longest addon callback forwarded to the main window. The addon host applies
/// the same limit.
const MAX_ADDON_CALLBACK_LENGTH: usize = 4096;

/// Payload of [`ADDON_REDIRECT_EVENT`].
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddonRedirectPayload {
    pub url: String,
    /// Scope of the native profile session when the callback arrived, or none
    /// once that session expired or locked. A protected profile expires after
    /// inactivity even while the window stays open, which the frontend cannot
    /// see until its next request.
    pub scope_id: Option<String>,
}

/// Checks the native profile session the same way commands do, so a callback
/// that arrives after the session expired is never delivered.
pub fn addon_redirect_payload(
    url: &Url,
    sessions: &ProfileSessions,
    owner: &str,
) -> AddonRedirectPayload {
    AddonRedirectPayload {
        url: url.to_string(),
        scope_id: sessions
            .current(owner)
            .ok()
            .flatten()
            .map(|session| session.scope_id.to_string()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DeepLinkRoute {
    /// Connect sign-in callback: captured for the profile flow, then broadcast.
    Auth,
    /// Addon sign-in callback: sent to the main window only.
    Addon,
    /// Addon sign-in callback that is too long to be valid: dropped.
    DroppedAddon,
    /// Anything else: broadcast in `deep-link-received`.
    Other,
}

pub fn route_deep_link(url: &Url) -> DeepLinkRoute {
    if url.as_str().starts_with("wealthfolio://auth/") {
        return DeepLinkRoute::Auth;
    }
    // Case-insensitive, so a variant spelling of the host never falls back to
    // the broadcast. The addon host then requires the exact route.
    if url.scheme() == "wealthfolio"
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("addon"))
    {
        if url.as_str().len() > MAX_ADDON_CALLBACK_LENGTH {
            return DeepLinkRoute::DroppedAddon;
        }
        return DeepLinkRoute::Addon;
    }
    DeepLinkRoute::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(url: &str) -> DeepLinkRoute {
        route_deep_link(&Url::parse(url).expect("test URL parses"))
    }

    #[test]
    fn connect_callbacks_keep_their_route() {
        assert_eq!(
            route("wealthfolio://auth/callback?code=abc&wf_profile_flow=x"),
            DeepLinkRoute::Auth
        );
    }

    #[test]
    fn addon_callbacks_never_take_the_broadcast_route() {
        assert_eq!(
            route("wealthfolio://addon/bank-sync/callback?code=abc&state=xyz"),
            DeepLinkRoute::Addon
        );
        for variant in [
            "wealthfolio://ADDON/bank-sync/callback?code=abc",
            "WEALTHFOLIO://addon/bank-sync/callback?code=abc",
            "wealthfolio://Addon/other/path?code=abc",
            "wealthfolio://addon",
        ] {
            assert_eq!(route(variant), DeepLinkRoute::Addon, "{variant}");
        }
    }

    #[test]
    fn overlong_addon_callbacks_are_dropped() {
        let long = format!(
            "wealthfolio://addon/bank-sync/callback?code={}",
            "a".repeat(MAX_ADDON_CALLBACK_LENGTH)
        );
        assert_eq!(route(&long), DeepLinkRoute::DroppedAddon);
    }

    #[test]
    fn addon_callbacks_carry_the_live_native_session_only() {
        let url = Url::parse("wealthfolio://addon/bank-sync/callback?code=abc&state=xyz")
            .expect("test URL parses");
        let sessions = ProfileSessions::default();
        assert_eq!(
            addon_redirect_payload(&url, &sessions, "main").scope_id,
            None
        );

        let session = sessions
            .issue("main", uuid::Uuid::new_v4(), true, None)
            .expect("session issued");
        let payload = addon_redirect_payload(&url, &sessions, "main");
        assert_eq!(payload.scope_id, Some(session.scope_id.to_string()));
        assert_eq!(payload.url, url.as_str());
        assert_eq!(
            addon_redirect_payload(&url, &sessions, "other").scope_id,
            None
        );

        sessions.revoke("main").expect("session revoked");
        assert_eq!(
            addon_redirect_payload(&url, &sessions, "main").scope_id,
            None
        );
    }

    #[test]
    fn other_links_keep_the_broadcast_route() {
        assert_eq!(route("wealthfolio://settings"), DeepLinkRoute::Other);
        assert_eq!(
            route("wealthfolio://addons/bank-sync/callback"),
            DeepLinkRoute::Other
        );
        assert_eq!(
            route("https://connect.wealthfolio.app/deeplink/x"),
            DeepLinkRoute::Other
        );
    }
}
