//! Typed bridge from the Wealthfolio core services to native Apple clients.
//!
//! UniFFI generates the Swift bindings from the exported items; see
//! `apps/apple/README.md` for the build. Everything a screen reads or writes
//! goes through `WealthfolioCore` in `api.rs`.

// The generated FFI scaffolding is `unsafe extern "C"` code; this crate is the
// FFI boundary, so the workspace's `unsafe_code` denial is lifted here only.
#![allow(unsafe_code)]

mod api;
mod context;
mod dashboard;
mod error;
mod events;
mod host_commands;
mod host_data_commands;
mod net_worth;
mod presentation;
mod profiles;
mod secrets;
mod spending;
mod types;

#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod dashboard_tests;

pub use api::{CoreConfig, WealthfolioCore};
pub use dashboard::*;
pub use error::BridgeError;
pub use events::{CoreEvent, CoreEventListener};
pub use net_worth::*;
pub use profiles::ProfileInfo;
pub use spending::*;
pub use types::*;

uniffi::setup_scaffolding!();

/// The bridge (and app) version, for the About screen.
/// The profiles in the app's data folder, for a chooser.
#[uniffi::export]
pub fn list_profiles(
    data_dir: String,
    app_identifier: String,
) -> Result<Vec<ProfileInfo>, BridgeError> {
    profiles::list(&data_dir, secrets::platform_secret_store(&app_identifier))
}

#[uniffi::export]
pub fn bridge_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
