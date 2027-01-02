// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod context;
mod data_dir;
mod database;
mod deep_links;
mod domain_events;
mod events;
mod listeners;
mod mcp;
mod portfolio_jobs;
mod profile_lifecycle;
mod profile_startup;
mod profiles;
mod scheduler;
mod secret_store;
mod services;

#[cfg(desktop)]
mod menu;
#[cfg(desktop)]
mod updater;

use std::sync::Arc;

use dotenvy::dotenv;
use log::error;
#[cfg(feature = "device-sync")]
use log::warn;
use tauri::{AppHandle, Emitter, Manager};

use events::emit_app_ready;
use tauri_plugin_deep_link::DeepLinkExt;

#[cfg(feature = "device-sync")]
fn start_sync_outbox_wake_worker(
    mut receiver: tokio::sync::mpsc::Receiver<()>,
    context: Arc<context::ServiceContext>,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        while receiver.recv().await.is_some() {
            while receiver.try_recv().is_ok() {}
            let was_running = context.device_sync_runtime().is_background_running().await;
            if let Err(err) =
                crate::commands::device_sync::ensure_background_engine_started(Arc::clone(&context))
                    .await
            {
                warn!(
                    "Failed to start background device sync engine after local outbox write: {}",
                    err
                );
                continue;
            }
            if was_running {
                context.device_sync_runtime().notify_sync_work_available();
            }
        }
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// Desktop-only setup
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(desktop)]
mod desktop {
    use super::*;

    /// Keeps library `tracing` events (MCP, market data, HTTP) out of the app's
    /// log file. The build enables `tracing/log`, which forwards them to `log`
    /// until a subscriber is set.
    pub fn silence_tracing() {
        let _ =
            tracing::subscriber::set_global_default(tracing::subscriber::NoSubscriber::default());
    }

    /// Sets up the application menu and its event handler.
    pub fn setup_menu(handle: &AppHandle, menu_bar_visible: bool) {
        if let Err(e) = menu::set_menu_visibility(handle, menu_bar_visible) {
            error!("Failed to apply menu visibility: {}", e);
        }

        handle.on_menu_event(move |app, event| {
            menu::handle_menu_event(app, event.id().as_ref());
        });
    }

    /// Initializes desktop-specific plugins.
    pub fn init_plugins(handle: &AppHandle) {
        let _ = handle.plugin(tauri_plugin_updater::Builder::new().build());
    }

    /// Opens the database asynchronously so the startup gate can render.
    pub fn setup(handle: AppHandle) {
        // Embedded MCP server: clear any stale lock file from an unclean
        // shutdown before the runtime's workers may start it again.
        mcp::remove_stale_lock(&handle);
        // Let the window render while the database opens. Database-dependent
        // commands stay gated until initialization succeeds; DatabaseRuntime
        // owns the background workers and retains their handles.
        tauri::async_runtime::spawn(async move {
            let context = handle
                .state::<profile_startup::ProfileStartup>()
                .initialize(&handle)
                .await;
            let menu_bar_visible = context
                .as_ref()
                .ok()
                .and_then(|context| context.as_ref())
                .and_then(|context| context.settings_service().get_settings().ok())
                .map(|settings| settings.menu_bar_visible)
                .unwrap_or(true);
            if let Err(error) = &context {
                // Keep the window open so the recovery gate can show the error.
                error!("Failed to open the database: {}", error);
            }
            let ready_handle = handle.clone();
            // Install the native menu and its handlers once, on the main thread,
            // after initialization has resolved the menu visibility setting.
            if let Err(error) = handle.run_on_main_thread(move || {
                setup_menu(&ready_handle, menu_bar_visible);
                // Preserve readiness notifications on failure too; the recovery
                // gate reads the runtime's stored status. On success, frontend
                // startup hooks own the initial portfolio update and update check.
                emit_app_ready(&ready_handle);
            }) {
                error!("Failed to finish desktop setup: {}", error);
                emit_app_ready(&handle);
            }
        });
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Mobile-only setup
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(mobile)]
mod mobile {
    use super::*;

    /// Initializes mobile-specific plugins.
    pub fn init_plugins(handle: &AppHandle) {
        let _ = handle.plugin(tauri_plugin_haptics::init());
        let _ = handle.plugin(tauri_plugin_barcode_scanner::init());

        // Native mobile web auth for OAuth callbacks.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = handle.plugin(tauri_plugin_web_auth::init());
        }

        // iOS-only native share sheet, tab bar and list sheets.
        #[cfg(target_os = "ios")]
        {
            let _ = handle.plugin(tauri_plugin_mobile_share::init());
            let _ = handle.plugin(tauri_plugin_native_navigation::init());
        }
    }

    /// Performs async setup on mobile without blocking the main thread.
    pub fn setup(handle: AppHandle) {
        tauri::async_runtime::spawn(async move {
            let startup = handle.state::<profile_startup::ProfileStartup>();
            match startup.initialize(&handle).await {
                Ok(_) => emit_app_ready(&handle),
                Err(e) => {
                    error!("Failed to initialize context on mobile: {}", e);
                    // Emit ready so UI can show error state
                    emit_app_ready(&handle);
                }
            }
        });
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Shared helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Returns the app data directory path.
fn get_app_data_dir(handle: &AppHandle) -> Result<String, Box<dyn std::error::Error>> {
    Ok(handle.path().app_data_dir()?.to_string_lossy().into_owned())
}

// ─────────────────────────────────────────────────────────────────────────────
// Application entry point
// ─────────────────────────────────────────────────────────────────────────────

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    dotenv().ok();

    #[cfg(desktop)]
    desktop::silence_tracing();

    let builder = tauri::Builder::default();

    // Single-instance must be the first plugin registered (per Tauri docs).
    // With the "deep-link" feature, it automatically forwards deep link URLs
    // to the existing instance's on_open_url handler instead of spawning a new process.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        // Focus the existing window when a second instance is attempted
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }));

    let builder = builder
        .plugin(
            tauri_plugin_log::Builder::new()
                .max_file_size(2 * 1024 * 1024)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(3))
                .level(if cfg!(debug_assertions) {
                    log::LevelFilter::Debug
                } else {
                    log::LevelFilter::Info
                })
                // Suppress verbose debug logs from the updater plugin
                .filter(|metadata| {
                    !metadata.target().starts_with("tauri_plugin_updater")
                        || metadata.level() <= log::Level::Info
                })
                .build(),
        )
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_deep_link::init());

    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_window_state::Builder::default().build());

    builder
        .setup(|app| {
            let handle = app.handle().clone();

            // Embedded MCP server state (commands need it managed up front)
            handle.manage(mcp::McpServerState::default());

            // Registry failures are recoverable. Platform setup opens profiles
            // asynchronously while this state serves the startup recovery UI.
            handle.manage(profile_startup::ProfileStartup::new(
                get_app_data_dir(&handle)?,
                handle.config().identifier.clone(),
            ));

            // Platform-specific plugin initialization
            #[cfg(desktop)]
            desktop::init_plugins(&handle);

            #[cfg(mobile)]
            mobile::init_plugins(&handle);

            // Setup event listeners (platform-agnostic)
            profiles::start_lock_monitor(handle.clone());
            profile_lifecycle::install(&handle);

            // Setup deep link handler
            let deep_link_handle = handle.clone();
            app.deep_link().on_open_url(move |event| {
                let urls = event.urls();
                log::debug!("Deep link received (count: {})", urls.len());
                for url in urls {
                    match deep_links::route_deep_link(&url) {
                        deep_links::DeepLinkRoute::Auth => {
                            if let Some(profiles) =
                                deep_link_handle.try_state::<profiles::NativeProfiles>()
                            {
                                let _ = profiles
                                    .registry
                                    .auth_flows
                                    .capture_native(profiles::NATIVE_OWNER, url.as_str());
                            }
                        }
                        // Addon callbacks carry an authorization code: only the
                        // main window receives them, never the broadcast below.
                        deep_links::DeepLinkRoute::Addon => {
                            if let Some(profiles) =
                                deep_link_handle.try_state::<profiles::NativeProfiles>()
                            {
                                let _ = deep_link_handle.emit_to(
                                    profiles::NATIVE_OWNER,
                                    deep_links::ADDON_REDIRECT_EVENT,
                                    deep_links::addon_redirect_payload(
                                        &url,
                                        &profiles.registry.sessions,
                                        profiles::NATIVE_OWNER,
                                    ),
                                );
                            }
                            continue;
                        }
                        deep_links::DeepLinkRoute::DroppedAddon => continue,
                        deep_links::DeepLinkRoute::Other => {}
                    }
                    let _ = deep_link_handle.emit("deep-link-received", url.to_string());
                }
            });

            // Platform-specific setup
            #[cfg(desktop)]
            desktop::setup(handle);

            #[cfg(mobile)]
            mobile::setup(handle);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            profiles::get_profile_state,
            profile_startup::retry_profile_startup,
            profile_startup::start_new_profile_setup,
            profile_startup::open_profile_data_folder,
            profiles::profile_auth_storage,
            profiles::capture_profile_auth_callback,
            profiles::create_profile,
            profiles::delete_profile,
            profiles::unlock_profile,
            profiles::lock_profile,
            profiles::profile_activity,
            profiles::update_profile,
            profiles::set_profile_password,
            profiles::recover_profile_password,
            // Account commands
            commands::account::get_accounts,
            commands::account::create_account,
            commands::account::update_account,
            commands::account::delete_account,
            // Activity commands
            commands::activity::search_activities,
            commands::activity::create_activity,
            commands::activity::update_activity,
            commands::activity::review_activity_split_effects,
            commands::activity::review_internal_transfer_pair_split_effects,
            commands::activity::save_activities,
            commands::activity::delete_activity,
            commands::activity::get_transfer_pair_for_activity,
            commands::activity::find_transfer_match_candidates,
            commands::activity::review_transfer_matches,
            commands::activity::save_internal_transfer_pair,
            commands::activity::convert_to_internal_transfer,
            commands::activity::review_convert_to_transfer_split_effects,
            commands::activity::link_transfer_activities,
            commands::activity::link_transfer_pairs,
            commands::activity::unlink_transfer_activities,
            commands::activity::check_activities_import,
            commands::activity::preview_import_assets,
            commands::activity::import_activities,
            commands::activity::get_account_import_mapping,
            commands::activity::save_account_import_mapping,
            commands::activity::link_account_template,
            commands::activity::list_import_templates,
            commands::activity::get_import_template,
            commands::activity::save_import_template,
            commands::activity::delete_import_template,
            commands::activity::check_existing_duplicates,
            commands::activity::parse_statement,
            commands::activity::interpret_statement,
            // Settings commands
            commands::settings::get_settings,
            commands::settings::is_auto_update_check_enabled,
            commands::settings::update_settings,
            commands::settings::get_latest_exchange_rates,
            commands::settings::get_exchange_rates_for_dates,
            commands::settings::update_exchange_rate,
            commands::settings::add_exchange_rate,
            commands::settings::delete_exchange_rate,
            // Spending commands
            commands::spending::get_spending_settings,
            commands::spending::update_spending_settings,
            commands::spending::list_cash_activities,
            commands::spending::search_cash_activities,
            commands::spending::set_activity_event,
            commands::spending::get_activity_assignments,
            commands::spending::assign_activity_category,
            commands::spending::unassign_activity_category,
            commands::spending::get_activity_splits,
            commands::spending::replace_activity_splits,
            commands::spending::clear_activity_splits,
            commands::spending::bulk_assign_categories,
            commands::spending::assign_uncategorized,
            commands::spending::list_categorization_rules,
            commands::spending::create_categorization_rule,
            commands::spending::update_categorization_rule,
            commands::spending::upsert_categorization_rule,
            commands::spending::delete_categorization_rule,
            commands::spending::rerun_categorization_rules,
            commands::spending::rerun_categorization_rules_detailed,
            commands::spending::get_rule_offer,
            commands::spending::preview_categorization_rule,
            commands::spending::preview_categorization_rule_counts,
            commands::spending::list_rule_presets,
            commands::spending::import_rule_preset,
            commands::spending::remove_rule_preset,
            commands::spending::list_payees,
            commands::spending::list_payee_brands,
            commands::spending::create_payee,
            commands::spending::update_payee,
            commands::spending::merge_payee,
            commands::spending::delete_payee,
            commands::spending::get_payee_usage,
            commands::spending::get_lookalike_payees,
            commands::spending::get_payee_matching,
            commands::spending::get_payees_matching,
            commands::spending::get_subscriptions,
            commands::spending::decide_subscription,
            commands::spending::update_subscription,
            commands::spending::merge_subscription_duplicates,
            commands::spending::set_activity_payees,
            commands::spending::set_unresolved_payees,
            commands::spending::list_similar_activities,
            commands::spending::resume_activity_payees,
            commands::spending::restore_activity_payees,
            commands::spending::get_payee_suggestions,
            commands::spending::accept_payee_suggestions,
            commands::spending::undo_payee_suggestions,
            commands::spending::list_event_types,
            commands::spending::create_event_type,
            commands::spending::update_event_type,
            commands::spending::delete_event_type,
            commands::spending::list_events,
            commands::spending::create_event,
            commands::spending::update_event,
            commands::spending::delete_event,
            commands::spending::get_budget,
            commands::spending::get_budget_readonly,
            commands::spending::get_spending_context,
            commands::spending::upsert_budget_target,
            commands::spending::delete_budget_target,
            commands::spending::upsert_budget_rollover_setting,
            commands::spending::delete_budget_rollover_setting,
            commands::spending::create_budget_group,
            commands::spending::update_budget_group,
            commands::spending::delete_budget_group,
            commands::spending::review_category_merge,
            commands::spending::merge_category,
            commands::spending::assign_category_to_group,
            commands::spending::reset_budget_groups,
            commands::spending::copy_budget_targets,
            commands::spending::get_spending_report,
            commands::spending::get_spending_insight,
            commands::spending::get_event_spending_summaries,
            // Goal commands
            commands::goal::create_goal,
            commands::goal::update_goal,
            commands::goal::delete_goal,
            commands::goal::get_goals,
            commands::goal::get_goal,
            commands::goal::get_goal_funding,
            commands::goal::save_goal_funding,
            commands::goal::get_goal_plan,
            commands::goal::save_goal_plan,
            commands::goal::delete_goal_plan,
            commands::goal::refresh_all_goal_summaries,
            commands::goal::refresh_goal_summary,
            commands::goal::get_retirement_overview,
            commands::goal::get_save_up_overview,
            commands::goal::preview_save_up_overview,
            // Portfolios (saved reporting scopes)
            commands::portfolios::get_portfolios,
            commands::portfolios::get_portfolio,
            commands::portfolios::create_portfolio,
            commands::portfolios::update_portfolio_entry,
            commands::portfolios::delete_portfolio_entry,
            // Portfolio commands
            commands::portfolio::get_holdings,
            commands::portfolio::get_holdings_list,
            commands::portfolio::get_holding,
            commands::portfolio::get_asset_holdings,
            commands::portfolio::get_asset_lots,
            commands::portfolio::get_portfolio_allocations,
            commands::portfolio::get_holdings_by_allocation,
            commands::portfolio::get_income_summary,
            commands::portfolio::get_historical_valuations,
            commands::portfolio::get_latest_valuations,
            commands::portfolio::get_current_valuation,
            commands::portfolio::calculate_accounts_simple_performance,
            commands::portfolio::update_portfolio,
            commands::portfolio::recalculate_portfolio,
            commands::portfolio::calculate_performance_summary,
            commands::portfolio::calculate_performance_history,
            commands::portfolio::get_realized_sales,
            commands::portfolio::get_performance_summaries,
            commands::portfolio::save_manual_holdings,
            commands::portfolio::import_holdings_csv,
            commands::portfolio::check_holdings_import,
            commands::portfolio::get_snapshots,
            commands::portfolio::get_snapshot_by_date,
            commands::portfolio::delete_snapshot,
            // Contribution limit commands
            commands::limits::get_contribution_limits,
            commands::limits::create_contribution_limit,
            commands::limits::update_contribution_limit,
            commands::limits::delete_contribution_limit,
            commands::limits::calculate_deposits_for_contribution_limit,
            commands::limits::get_contribution_limit_details,
            commands::limits::set_contribution_activity_excluded,
            commands::cloud_backups::cloud_backup_action,
            commands::cloud_backups::cloud_backup_capture,
            commands::cloud_backups::cloud_backup_download,
            commands::cloud_backups::cloud_backup_restore_preview,
            // Utility commands
            commands::utilities::save_text_file_with_dialog,
            commands::utilities::save_file_with_dialog,
            commands::utilities::write_pending_export_text_file,
            commands::utilities::write_pending_export_file,
            commands::utilities::export_data_file,
            commands::utilities::get_data_export_summary,
            commands::utilities::open_external_url,
            commands::utilities::get_app_info,
            commands::utilities::profile_transfer_file,
            commands::utilities::check_for_updates,
            commands::utilities::install_app_update,
            commands::utilities::backup_database,
            commands::utilities::list_database_backups,
            commands::utilities::open_database_backup_folder,
            commands::utilities::delete_database_backup,
            commands::utilities::export_database_backup,
            commands::utilities::inspect_database_backup,
            commands::utilities::inspect_saved_database_backup,
            commands::utilities::discard_database_backup_import,
            commands::utilities::restore_database_backup_import,
            commands::utilities::recover_database_from_import,
            commands::utilities::get_database_startup_status,
            commands::utilities::retry_database_startup,
            // Database encryption commands
            commands::database::get_database_encryption_status,
            commands::database::set_database_encryption_enabled,
            // Asset commands
            commands::asset::get_asset_profile,
            commands::asset::get_assets,
            commands::asset::update_asset_profile,
            commands::asset::update_quote_mode,
            commands::asset::delete_asset,
            commands::asset::create_asset,
            // Entity image commands
            commands::entity_image::list_entity_images,
            commands::entity_image::get_entity_image,
            commands::entity_image::set_entity_image,
            commands::entity_image::delete_entity_image,
            // Institution commands
            commands::institutions::get_institutions,
            commands::institutions::create_institution,
            commands::institutions::rename_institution,
            commands::institutions::delete_institution,
            // Alternative asset commands
            commands::alternative_assets::create_alternative_asset,
            commands::alternative_assets::update_alternative_asset_valuation,
            commands::alternative_assets::update_alternative_asset_metadata,
            commands::alternative_assets::delete_alternative_asset,
            commands::alternative_assets::link_liability,
            commands::alternative_assets::unlink_liability,
            commands::alternative_assets::get_net_worth,
            commands::alternative_assets::get_net_worth_history,
            commands::alternative_assets::get_alternative_holdings,
            commands::alternative_assets::calculate_loan,
            commands::alternative_assets::recalculate_loan,
            commands::alternative_assets::apply_loan_action,
            commands::alternative_assets::get_loan_payments,
            commands::alternative_assets::preview_loan_terms,
            commands::alternative_assets::link_loan_payment,
            // Market data commands
            commands::market_data::search_symbol,
            commands::market_data::resolve_symbol_quote,
            commands::market_data::synch_quotes,
            commands::market_data::sync_market_data,
            commands::market_data::reset_provider_history,
            commands::market_data::reset_all_provider_history,
            commands::market_data::update_quote,
            commands::market_data::delete_quote,
            commands::market_data::get_quote_history,
            commands::market_data::get_latest_quotes,
            commands::market_data::get_market_data_providers,
            commands::market_data::check_quotes_import,
            commands::market_data::import_quotes_csv,
            commands::market_data::get_exchanges,
            commands::market_data::fetch_dividends,
            // Taxonomy commands
            commands::taxonomy::get_taxonomies,
            commands::taxonomy::get_taxonomy,
            commands::taxonomy::create_taxonomy,
            commands::taxonomy::update_taxonomy,
            commands::taxonomy::delete_taxonomy,
            commands::taxonomy::create_category,
            commands::taxonomy::update_category,
            commands::taxonomy::delete_category,
            commands::taxonomy::move_category,
            commands::taxonomy::import_taxonomy_json,
            commands::taxonomy::export_taxonomy_json,
            commands::taxonomy::get_asset_taxonomy_assignments,
            commands::taxonomy::assign_asset_to_category,
            commands::taxonomy::replace_asset_taxonomy_assignments,
            commands::taxonomy::remove_asset_taxonomy_assignment,
            // Taxonomy migration commands
            commands::taxonomy::get_migration_status,
            commands::taxonomy::migrate_legacy_classifications,
            // Platform commands
            commands::platform::get_platform,
            commands::platform::is_mobile,
            commands::platform::is_desktop,
            // Secrets commands
            commands::secrets::set_secret,
            commands::secrets::get_secret,
            commands::secrets::delete_secret,
            commands::secrets::set_addon_secret,
            commands::secrets::get_addon_secret,
            commands::secrets::delete_addon_secret,
            commands::addon_network::addon_network_request,
            commands::addon_network::register_dev_addon_manifest,
            commands::addon_network::unregister_dev_addon_manifest,
            // Provider settings commands
            commands::providers_settings::get_market_data_providers_settings,
            commands::providers_settings::update_market_data_provider_settings,
            // AI provider commands
            commands::ai_providers::get_ai_providers,
            commands::ai_providers::update_ai_provider_settings,
            commands::ai_providers::set_default_ai_provider,
            commands::ai_providers::list_ai_models,
            // AI chat commands
            commands::ai_chat::stream_ai_chat,
            commands::ai_chat::list_ai_threads,
            commands::ai_chat::get_ai_thread,
            commands::ai_chat::get_ai_thread_messages,
            commands::ai_chat::update_ai_thread,
            commands::ai_chat::delete_ai_thread,
            commands::ai_chat::add_ai_thread_tag,
            commands::ai_chat::remove_ai_thread_tag,
            commands::ai_chat::get_ai_thread_tags,
            commands::ai_chat::update_tool_result,
            // MCP server (Agent Access) commands
            commands::mcp::mcp_get_status,
            commands::mcp::mcp_set_enabled,
            commands::mcp::mcp_set_audit_enabled,
            commands::mcp::mcp_set_auto_start,
            commands::mcp::mcp_start,
            commands::mcp::mcp_stop,
            commands::mcp::mcp_list_audit_log,
            commands::mcp::mcp_purge_audit_log,
            commands::mcp::mcp_list_tokens,
            commands::mcp::mcp_create_token,
            commands::mcp::mcp_delete_token,
            commands::mcp::mcp_update_token_scopes,
            // Addon commands
            commands::addon::extract_addon_zip,
            commands::addon::install_addon_zip,
            commands::addon::list_installed_addons,
            commands::addon::toggle_addon,
            commands::addon::uninstall_addon,
            commands::addon::load_addon_for_runtime,
            commands::addon::load_addon_asset,
            commands::addon::get_enabled_addons_on_startup,
            commands::addon::check_addon_update,
            commands::addon::check_all_addon_updates,
            commands::addon::update_addon_from_store_by_id,
            commands::addon::fetch_addon_store_listings,
            commands::addon::download_addon_to_staging,
            commands::addon::install_addon_from_staging,
            commands::addon::update_addon_network_approvals,
            commands::addon::clear_addon_staging,
            commands::addon::submit_addon_rating,
            commands::addon::get_addon_storage_item,
            commands::addon::set_addon_storage_item,
            commands::addon::delete_addon_storage_item,
            // Sync commands
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::wealthfolio_connect::store_sync_session,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::wealthfolio_connect::post_login_bootstrap,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::wealthfolio_connect::clear_sync_session,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::wealthfolio_connect::get_sync_session_status,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::wealthfolio_connect::restore_sync_session,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::get_household_shared_net_worth,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::start_household_partner_pairing,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::claim_household_partner_pairing,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::poll_household_partner_pairing,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::update_household_shared_accounts,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::publish_household_shared_balances,
            #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
            commands::household_sharing::revoke_household_share_grant,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::sync_broker_data,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::broker_ingest_run,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_synced_accounts,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::list_broker_connections,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::list_broker_accounts,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::list_broker_relink_candidates,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::preview_broker_relink,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::resolve_broker_relink,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::resolve_ambiguous_relink_activity,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_broker_readiness,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::upgrade_broker_vault,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::create_broker_portal_url,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::remove_broker_connection,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::update_broker_account_preferences,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::emergency_disconnect_all_brokerages,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_subscription_plans,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_subscription_plans_public,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_user_info,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_broker_sync_states,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_broker_ingest_states,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_import_runs,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_data_import_runs,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::get_broker_sync_profile,
            #[cfg(feature = "connect-sync")]
            commands::brokers_sync::save_broker_sync_profile_rules,
            // Device sync commands
            #[cfg(feature = "device-sync")]
            commands::device_sync::get_device,
            #[cfg(feature = "device-sync")]
            commands::device_sync::list_devices,
            #[cfg(feature = "device-sync")]
            commands::device_sync::update_device,
            #[cfg(feature = "device-sync")]
            commands::device_sync::delete_device,
            #[cfg(feature = "device-sync")]
            commands::device_sync::revoke_device,
            // Sync reset & device signing key
            #[cfg(feature = "device-sync")]
            commands::device_sync::reset_team_sync,
            #[cfg(feature = "device-sync")]
            commands::device_sync::reset_device_trust_recoverable,
            #[cfg(feature = "device-sync")]
            commands::device_sync::reset_device_trust_destructive,
            #[cfg(feature = "device-sync")]
            commands::device_sync::reset_portfolio_sync_data,
            #[cfg(feature = "device-sync")]
            commands::device_sync::bind_device_signing_key,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_engine_status,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_pairing_source_status,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_trigger_cycle,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_start_background_engine,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_stop_background_engine,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_generate_snapshot_now,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_cancel_snapshot_upload,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_set_paused,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_set_portfolio_sync_enabled,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_retry_unresolved,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_dismiss_unresolved,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_get_report,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_identity_status,
            // Pairing (Scoped Rust-owned sessions)
            #[cfg(feature = "device-sync")]
            commands::device_sync::start_pairing_session,
            #[cfg(feature = "device-sync")]
            commands::device_sync::poll_pairing_session,
            #[cfg(feature = "device-sync")]
            commands::device_sync::cancel_pairing_session,
            #[cfg(feature = "device-sync")]
            commands::device_sync::claim_pairing_session,
            #[cfg(feature = "device-sync")]
            commands::device_sync::poll_pairing_keys,
            // Composite pairing endpoints
            #[cfg(feature = "device-sync")]
            commands::device_sync::complete_pairing_with_transfer,
            // Restore operation (receiving device)
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_start_restore,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_get_restore,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_approve_restore,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_retry_restore,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_cancel_restore,
            #[cfg(feature = "device-sync")]
            commands::device_sync::device_sync_begin_pairing_restore,
            // Device enroll service (high-level commands)
            #[cfg(feature = "device-sync")]
            commands::device_enroll_service::get_device_sync_state,
            #[cfg(feature = "device-sync")]
            commands::device_enroll_service::enable_device_sync,
            #[cfg(feature = "device-sync")]
            commands::device_enroll_service::clear_device_sync_data,
            #[cfg(feature = "device-sync")]
            commands::device_enroll_service::reinitialize_device_sync,
            // Custom provider commands
            commands::custom_provider::get_custom_providers,
            commands::custom_provider::create_custom_provider,
            commands::custom_provider::update_custom_provider,
            commands::custom_provider::delete_custom_provider,
            commands::custom_provider::test_custom_provider_source,
            // Health commands
            commands::health::get_health_status,
            commands::health::run_health_checks,
            commands::health::dismiss_health_issue,
            commands::health::restore_health_issue,
            commands::health::get_dismissed_health_issues,
            commands::health::execute_health_fix,
            commands::health::get_health_config,
            commands::health::update_health_config,
            // Allocation target commands
            commands::allocation_targets::list_allocation_targets,
            commands::allocation_targets::get_allocation_target,
            commands::allocation_targets::create_allocation_target,
            commands::allocation_targets::update_allocation_target,
            commands::allocation_targets::archive_allocation_target,
            commands::allocation_targets::delete_allocation_target,
            commands::allocation_targets::list_allocation_target_weights,
            commands::allocation_targets::save_allocation_target_weights,
            commands::allocation_targets::save_allocation_target_with_weights,
            commands::allocation_targets::list_target_constraints,
            commands::allocation_targets::save_target_constraints,
            commands::allocation_targets::get_allocation_target_drift,
            commands::allocation_targets::generate_calculated_adjustments,
            commands::allocation_targets::calculate_allocation_worksheet,
            // RetirementPlan-based FIRE commands
            commands::fire::calculate_retirement_projection,
            commands::fire::run_retirement_decision_sensitivity_map,
            commands::fire::run_retirement_monte_carlo,
            commands::fire::run_retirement_scenario_analysis,
            commands::fire::run_retirement_sorr,
            commands::fire::run_retirement_stress_tests,
        ])
        .build(tauri::generate_context!())
        // Failure to construct the application is terminal; no command runtime exists yet.
        .expect("Failed to build Wealthfolio application")
        .run(|_handle, event| {
            #[cfg(mobile)]
            if let tauri::RunEvent::WindowEvent {
                event: window_event,
                ..
            } = &event
            {
                let suspended = match window_event {
                    tauri::WindowEvent::Suspended => Some(true),
                    tauri::WindowEvent::Resumed => Some(false),
                    _ => None,
                };
                if let Some(suspended) = suspended {
                    if let Some(startup) = _handle.try_state::<profile_startup::ProfileStartup>() {
                        startup
                            .backup_suspended
                            .store(suspended, std::sync::atomic::Ordering::SeqCst);
                    }
                    if let Some(profiles) = _handle.try_state::<profiles::NativeProfiles>() {
                        if let Ok(Some(runtime)) = profiles.active() {
                            runtime.backup_scheduler.set_paused(suspended);
                        }
                    }
                }
            }
            #[cfg(mobile)]
            if matches!(
                &event,
                tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::Resumed,
                    ..
                }
            ) {
                if let Some(context) = _handle
                    .try_state::<profiles::NativeProfiles>()
                    .and_then(|profiles| profiles.try_context())
                {
                    listeners::refresh_portfolio_on_resume(_handle.clone(), context.clone());
                    #[cfg(feature = "device-sync")]
                    tauri::async_runtime::spawn(async move {
                        if context.is_active() {
                            let _ = commands::device_sync::share_backup_access(&context).await;
                            if !context
                                .app_sync_repository()
                                .is_sync_paused()
                                .unwrap_or(false)
                            {
                                let was_running =
                                    context.device_sync_runtime().is_background_running().await;
                                let _ = commands::device_sync::ensure_background_engine_started(
                                    context.clone(),
                                )
                                .await;
                                if was_running {
                                    context.device_sync_runtime().notify_sync_work_available();
                                }
                            }
                        }
                    });
                }
            }

            // Desktop quits and restarts end here, including macOS Quit, which
            // skips ExitRequested. The Windows updater does not: its installer
            // step exits the process itself. Releasing the database also stops
            // the MCP server (deleting mcp.lock) and the device sync engine.
            #[cfg(desktop)]
            if matches!(event, tauri::RunEvent::Exit) {
                profiles::release_for_exit(_handle);
            }
        });
}

#[cfg(all(test, desktop))]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static FORWARDED: AtomicUsize = AtomicUsize::new(0);

    struct CountEvents;

    impl log::Log for CountEvents {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }

        fn log(&self, record: &log::Record) {
            if record.target() == "silence_tracing_test" {
                FORWARDED.fetch_add(1, Ordering::SeqCst);
            }
        }

        fn flush(&self) {}
    }

    #[test]
    fn library_tracing_events_stay_out_of_the_log() {
        log::set_logger(&CountEvents).expect("no other test sets a logger");
        log::set_max_level(log::LevelFilter::Trace);

        log::warn!(target: "silence_tracing_test", "the logger works");
        assert_eq!(FORWARDED.load(Ordering::SeqCst), 1);

        super::desktop::silence_tracing();
        tracing::warn!(target: "silence_tracing_test", "from a library");
        assert_eq!(FORWARDED.load(Ordering::SeqCst), 1);
    }
}
