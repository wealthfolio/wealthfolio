pub mod ai_environment;
pub mod api;
pub mod auth;
pub mod config;
pub mod database_restore;
mod domain_events;
pub mod error;
pub mod events;
pub mod features;
mod main_lib;
pub mod mcp;
pub mod models;
pub mod oidc;
#[cfg(feature = "otel")]
mod otel;
pub mod scheduler;
mod secrets;
pub mod static_files;

pub use ai_environment::ServerAiEnvironment;
pub use main_lib::{
    build_state, init_tracing, init_tracing_with_export, run_database_maintenance,
    run_profile_database_maintenance, AppState, TraceExport,
};

pub mod profiles;
