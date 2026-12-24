//! UIKit navigation for the iOS app: a tab bar over the web view, list sheets, and
//! pull to refresh.
//!
//! The web app owns the content, the translations and the routing. It sends what to
//! draw through the plugin's commands, and hears taps, search text, dismissals and pulls
//! through the channel it opens first. See `docs/architecture/ios-native-navigation.md`.
#![cfg(target_os = "ios")]

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

tauri::ios_plugin_binding!(init_plugin_native_navigation);

/// Initializes the plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("native-navigation")
        .setup(|_app, api| {
            api.register_ios_plugin(init_plugin_native_navigation)?;
            Ok(())
        })
        .build()
}
