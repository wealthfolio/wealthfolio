//! Routing of `wealthfolio://` deep links.
//!
//! Connect sign-in callbacks (`wealthfolio://auth/`) are captured for the
//! profile flow and broadcast in `deep-link-received`, as before. Addon
//! sign-in callbacks (`wealthfolio://addon/`) carry an authorization code, so
//! they never join that broadcast: they go to the main window only, where the
//! addon host checks them against the flow the addon started and delivers them
//! to that addon alone. They are never logged.

use tauri::Url;

/// Event that carries an addon sign-in callback to the main window.
pub const ADDON_REDIRECT_EVENT: &str = "addon-redirect-received";

/// Longest addon callback forwarded to the main window. The addon host applies
/// the same limit.
const MAX_ADDON_CALLBACK_LENGTH: usize = 4096;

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
