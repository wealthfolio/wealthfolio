//! One program for the tests that leave process-wide state alone, since each test
//! program links the whole server (about 300 MB). Tests run in parallel here, so a
//! test that sets environment variables belongs in its own file beside this folder.

mod activity_import_body_limit;
mod addon_zip_body_limit;
mod asset_pricing_mode_api;
mod cloud_backup_restore;
mod contribution_limits_api;
mod database_error_status;
mod database_ownership;
mod database_secret_file;
mod income_summary_api;
mod manual_holdings_api;
mod profiles;
mod spending_rule_delete_api;
mod storage_paths;
#[cfg(all(unix, feature = "otel"))]
mod trace_export;
mod validation_refusal_codes;
mod valuations_api;
