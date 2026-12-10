//! Answers the add-on host page (apps/apple/AddonHost): the web app's own
//! add-on host code calls `invoke(command, args)` as it does under Tauri, and
//! the app hands each call here. Every command keeps its desktop name, its
//! camelCase arguments, its result shape and its error shape, so the host
//! code and every add-on behave as on desktop. Each arm does what the named
//! command in `apps/tauri/src/commands/` does, against the same core
//! services; commands this app cannot serve yet answer `not_implemented`.
//!
//! Permissions are checked before a call gets here, by the same host-code
//! guard as on desktop (`apps/frontend/src/addons/type-bridge.ts`).

use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Map, Value};
use wealthfolio_core::addons::{
    self,
    network::{resolve_addon_network_auth_header, AddonNetworkRequest},
    AddonServiceTrait, AddonUpdateCheckResult, AddonUpdateInfo,
};
use wealthfolio_core::errors::PublicError;
use wealthfolio_core::secrets::{addon_secret_service_id, legacy_addon_secret_service_id};

use crate::api::{PortfolioJobs, WealthfolioCore};
use crate::context::CoreContext;

/// A command's result or its error, as Tauri would serialize them.
pub(crate) type HostResult = Result<Value, Value>;

/// The arguments of one call, read by their camelCase names as Tauri does.
pub(crate) struct Args(Map<String, Value>);

impl Args {
    /// A required argument.
    pub(crate) fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, Value> {
        let value = self.0.get(name).cloned().unwrap_or(Value::Null);
        serde_json::from_value(value)
            .map_err(|error| json!(format!("invalid args `{name}` for command: {error}")))
    }

    /// An optional argument: missing and null are both `None`.
    pub(crate) fn opt<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Value> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.get(name).map(Some),
        }
    }
}

/// Serializes a command's value.
pub(crate) fn ok<T: Serialize>(value: T) -> HostResult {
    serde_json::to_value(value).map_err(|_| json!("internal_error"))
}

/// A plain-text error, as the desktop commands that return `Result<_, String>` send it.
pub(crate) fn text_error(message: impl Into<String>) -> Value {
    Value::String(message.into())
}

/// The error a command this app does not serve yet answers.
pub(crate) fn not_implemented() -> Value {
    text_error("not_implemented")
}

/// Package refusals the add-on screens explain are sent as their code alone
/// (`addon_error` in the desktop add-on commands).
fn addon_error(error: String) -> Value {
    text_error(PublicError::from_control_message(&error).map_or(error, |public| public.error_code))
}

fn decode_zip_data(zip_data_b64: String) -> Result<Vec<u8>, Value> {
    BASE64
        .decode(zip_data_b64)
        .map_err(|error| text_error(format!("Invalid add-on zip data: {error}")))
}

fn unknown_update(
    addon_id: String,
    current_version: String,
    error: String,
) -> AddonUpdateCheckResult {
    AddonUpdateCheckResult {
        addon_id,
        update_info: AddonUpdateInfo {
            current_version,
            latest_version: "unknown".to_string(),
            update_available: false,
            download_url: None,
            sha256: None,
            release_notes: None,
            release_date: None,
            changelog_url: None,
            is_critical: None,
            has_breaking_changes: None,
            min_wealthfolio_version: None,
        },
        error: Some(error),
    }
}

/// `apps/tauri/src/commands/addon.rs`, `addon_network.rs` and the add-on
/// secret commands in `secrets.rs`.
async fn dispatch_addon(context: &CoreContext, command: &str, args: &Args) -> Option<HostResult> {
    let service = &context.addon_service;
    let result = match command {
        "list_installed_addons" => service
            .list_installed_addons()
            .map_err(text_error)
            .and_then(ok),
        "load_addon_for_runtime" => {
            async {
                let addon_id: String = args.get("addonId")?;
                service
                    .load_addon_for_runtime(&addon_id)
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "load_addon_asset" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let asset_id: String = args.get("assetId")?;
                let service = service.clone();
                // Desktop sends raw bytes; the adapter also accepts a byte array.
                let asset = tokio::task::spawn_blocking(move || {
                    service.load_addon_asset(&addon_id, &asset_id)
                })
                .await
                .map_err(|error| text_error(format!("Addon asset task failed: {error}")))?
                .map_err(text_error)?;
                ok(asset.bytes)
            }
            .await
        }
        "get_enabled_addons_on_startup" => service
            .get_enabled_addons_on_startup()
            .map_err(text_error)
            .and_then(ok),
        "install_addon_zip" => {
            async {
                let zip_data = decode_zip_data(args.get("zipDataB64")?)?;
                let enable: Option<bool> = args.opt("enableAfterInstall")?;
                let hosts: Option<Vec<String>> = args.opt("approvedNetworkHosts")?;
                service
                    .install_addon_zip(zip_data, enable.unwrap_or(true), hosts.unwrap_or_default())
                    .await
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "extract_addon_zip" => {
            async {
                let zip_data = decode_zip_data(args.get("zipDataB64")?)?;
                addons::extract_addon_zip_internal(zip_data)
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "toggle_addon" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let enabled: bool = args.get("enabled")?;
                service
                    .toggle_addon(&addon_id, enabled)
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "uninstall_addon" => {
            async {
                let addon_id: String = args.get("addonId")?;
                service
                    .uninstall_addon(&addon_id)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "check_addon_update" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let current_version: String = args.get("currentVersion")?;
                match addons::check_addon_update_from_api(&addon_id, &current_version).await {
                    Ok(result) => ok(result),
                    Err(error) => ok(unknown_update(addon_id, current_version, error)),
                }
            }
            .await
        }
        "check_all_addon_updates" => {
            async {
                let mut results = Vec::new();
                for addon in service.list_installed_addons().map_err(text_error)? {
                    let id = addon.metadata.id;
                    let version = addon.metadata.version;
                    results.push(
                        match addons::check_addon_update_from_api(&id, &version).await {
                            Ok(result) => result,
                            Err(error) => unknown_update(id, version, error),
                        },
                    );
                }
                ok(results)
            }
            .await
        }
        "update_addon_from_store_by_id" => {
            async {
                let addon_id: String = args.get("addonId")?;
                service
                    .update_addon_from_store(&addon_id)
                    .await
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "fetch_addon_store_listings" => addons::fetch_addon_store_listings()
            .await
            .map_err(text_error)
            .and_then(ok),
        "download_addon_to_staging" => {
            async {
                let addon_id: String = args.get("addonId")?;
                service
                    .download_addon_to_staging(&addon_id)
                    .await
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "install_addon_from_staging" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let enable: Option<bool> = args.opt("enableAfterInstall")?;
                let hosts: Option<Vec<String>> = args.opt("approvedNetworkHosts")?;
                service
                    .install_addon_from_staging(
                        &addon_id,
                        enable.unwrap_or(true),
                        hosts.unwrap_or_default(),
                    )
                    .await
                    .map_err(addon_error)
                    .and_then(ok)
            }
            .await
        }
        "update_addon_network_approvals" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let hosts: Vec<String> = args.get("approvedNetworkHosts")?;
                service
                    .update_addon_network_approvals(&addon_id, hosts)
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "clear_addon_staging" => {
            async {
                let addon_id: Option<String> = args.opt("addonId")?;
                service
                    .clear_staging(addon_id.as_deref())
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "submit_addon_rating" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let rating: u8 = args.get("rating")?;
                let review: Option<String> = args.opt("review")?;
                addons::submit_addon_rating(&addon_id, rating, review, &context.rating_instance_id)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "get_addon_storage_item" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                service
                    .get_addon_storage_item(&addon_id, &key)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "set_addon_storage_item" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                let value: String = args.get("value")?;
                service
                    .set_addon_storage_item(&addon_id, &key, &value)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "delete_addon_storage_item" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                service
                    .delete_addon_storage_item(&addon_id, &key)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "addon_network_request" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let mut request: AddonNetworkRequest = args.get("request")?;
                request.injected_authorization = resolve_addon_network_auth_header(
                    &addon_id,
                    request.auth.as_ref(),
                    context.secret_store.as_ref(),
                )
                .map_err(text_error)?;
                service
                    .addon_network_request(&addon_id, request)
                    .await
                    .map_err(text_error)
                    .and_then(ok)
            }
            .await
        }
        "set_addon_secret" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                let secret: String = args.get("secret")?;
                let store = &context.secret_store;
                let service_id = addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                let legacy_id =
                    legacy_addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                store
                    .set_secret(&service_id, &secret)
                    .map_err(|e| text_error(e.public_error().error_code))?;
                store
                    .delete_secret(&legacy_id)
                    .map_err(|e| text_error(e.public_error().error_code))
                    .and_then(ok)
            }
            .await
        }
        "get_addon_secret" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                let store = &context.secret_store;
                let code = |e: wealthfolio_core::Error| text_error(e.public_error().error_code);
                let service_id = addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                if let Some(secret) = store.get_secret(&service_id).map_err(code)? {
                    return ok(Some(secret));
                }
                let legacy_id =
                    legacy_addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                let legacy = store.get_secret(&legacy_id).map_err(code)?;
                if let Some(secret) = legacy.as_deref() {
                    store.set_secret(&service_id, secret).map_err(code)?;
                    store.delete_secret(&legacy_id).map_err(code)?;
                }
                ok(legacy)
            }
            .await
        }
        "delete_addon_secret" => {
            async {
                let addon_id: String = args.get("addonId")?;
                let key: String = args.get("key")?;
                let store = &context.secret_store;
                let code = |e: wealthfolio_core::Error| text_error(e.public_error().error_code);
                let service_id = addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                let legacy_id =
                    legacy_addon_secret_service_id(&addon_id, &key).map_err(text_error)?;
                store.delete_secret(&service_id).map_err(code)?;
                store.delete_secret(&legacy_id).map_err(code).and_then(ok)
            }
            .await
        }
        _ => return None,
    };
    Some(result)
}

async fn dispatch(
    context: Arc<CoreContext>,
    jobs: PortfolioJobs,
    command: String,
    args: Args,
) -> HostResult {
    if let Some(result) = dispatch_addon(&context, &command, &args).await {
        return result;
    }
    if let Some(result) =
        crate::host_data_commands::dispatch(&context, &jobs, &command, &args).await
    {
        return result;
    }
    Err(not_implemented())
}

#[uniffi::export(async_runtime = "tokio")]
impl WealthfolioCore {
    /// Runs one add-on host command and returns `{"ok": value}` or
    /// `{"error": value}` as JSON text. See this module's documentation.
    pub async fn invoke_host_command(&self, command: String, args_json: String) -> String {
        let args = match serde_json::from_str::<Value>(&args_json) {
            Ok(Value::Object(map)) => Ok(Args(map)),
            Ok(Value::Null) => Ok(Args(Map::new())),
            _ => Err(text_error("invalid args for command")),
        };
        let result = match (args, self.context()) {
            (Ok(args), Ok(context)) => self
                .handle
                .spawn(dispatch(
                    context.clone(),
                    self.portfolio_jobs(context),
                    command,
                    args,
                ))
                .await
                .unwrap_or_else(|_| Err(text_error("internal_error"))),
            (Err(error), _) => Err(error),
            (_, Err(_)) => Err(text_error("internal_error")),
        };
        match result {
            Ok(value) => json!({ "ok": value }).to_string(),
            Err(error) => json!({ "error": error }).to_string(),
        }
    }
}
