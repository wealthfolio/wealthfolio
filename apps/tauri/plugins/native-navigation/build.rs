const COMMANDS: &[&str] = &[
    "listen",
    "set_tab_bar",
    "select_tab",
    "set_tab_bar_hidden",
    "present_sheet",
    "update_sheet",
    "dismiss_sheet",
    "follow_pull",
    "finish_refresh",
];

/// The app's minimum iOS version, as in `gen/apple/project.yml` and `ios/Package.swift`.
const IOS_DEPLOYMENT_TARGET: &str = "16.0";

fn main() {
    // The Tauri CLI and a plain `cargo check` both ask for an older iOS, which lacks
    // the sheet APIs that the Swift sources use.
    std::env::set_var("IPHONEOS_DEPLOYMENT_TARGET", IOS_DEPLOYMENT_TARGET);
    tauri_plugin::Builder::new(COMMANDS).ios_path("ios").build();
}
