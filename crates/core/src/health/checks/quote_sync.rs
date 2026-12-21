//! Quote sync error health check.
//!
//! Detects assets that are consistently failing to sync quotes.

use async_trait::async_trait;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::assets::{Asset, AssetKind, AssetServiceTrait, QuoteMode};
use crate::errors::Result;
use crate::fx::{normalize_currency_code, FxServiceTrait};
use crate::health::model::{
    AffectedItem, DiagnosticDomain, Evidence, FixAction, HealthCategory, HealthDiagnostic,
    HealthEntityRef, HealthIssue, NavigateAction, Severity,
};
use crate::health::traits::{HealthCheck, HealthContext};
use crate::quotes::{QuoteServiceTrait, TurnedOffProvider};

/// Data about an asset with sync errors.
#[derive(Debug, Clone)]
pub struct QuoteSyncErrorInfo {
    /// Asset ID
    pub asset_id: String,
    /// Symbol for display
    pub symbol: String,
    /// Number of consecutive sync failures
    pub error_count: i32,
    /// Last error message
    pub last_error: Option<String>,
    /// Market value in base currency (if held)
    pub market_value: f64,
    /// Whether this asset has ever synced successfully (has any quotes)
    pub has_synced_before: bool,
    /// The asset's preferred provider, when it is turned off and the last
    /// historical quote fetch failed.
    pub turned_off_provider: Option<TurnedOffProvider>,
}

/// Gathers quote sync errors from the sync state.
///
/// Returns a list of assets that have sync errors, along with their symbols and market values.
///
/// # Arguments
/// * `quote_service` - The quote service for accessing sync state
/// * `asset_service` - The asset service for looking up asset symbols
/// * `holding_market_values` - Map of asset_id -> market_value from current holdings
/// * `latest_quote_times` - Map of asset_id -> last quote timestamp (to detect never-synced assets)
pub fn gather_quote_sync_errors(
    quote_service: &dyn QuoteServiceTrait,
    asset_service: &dyn AssetServiceTrait,
    holding_market_values: &HashMap<String, f64>,
    latest_quote_times: &HashMap<String, chrono::DateTime<chrono::Utc>>,
    fx_service: Option<&dyn FxServiceTrait>,
) -> Vec<QuoteSyncErrorInfo> {
    // Get sync states with errors, with any turned-off preferred provider
    let sync_states_with_errors =
        match quote_service.get_sync_states_with_errors_and_turned_off_providers() {
            Ok(states) => states,
            Err(_) => return Vec::new(),
        };

    if sync_states_with_errors.is_empty() {
        return Vec::new();
    }

    // Get asset IDs that have errors
    let asset_ids_set: HashSet<String> = sync_states_with_errors
        .iter()
        .map(|(s, _)| s.asset_id.clone())
        .collect();

    // Get all assets and filter to those with errors
    let all_assets = match asset_service.get_assets() {
        Ok(assets) => assets,
        Err(_) => return Vec::new(),
    };

    let failing_assets: Vec<Asset> = all_assets
        .into_iter()
        .filter(|asset| asset_ids_set.contains(&asset.id))
        .collect();
    let fx_ids: Vec<String> = failing_assets
        .iter()
        .filter(|asset| asset.kind == AssetKind::Fx)
        .map(|asset| asset.id.clone())
        .collect();
    let quoted_ids: HashSet<String> = if fx_service.is_some() && !fx_ids.is_empty() {
        match quote_service.get_latest_quotes(&fx_ids) {
            Ok(quotes) => quotes.into_keys().collect(),
            // If quote history cannot be read, keep reporting these failures.
            Err(_) => fx_ids.into_iter().collect(),
        }
    } else {
        HashSet::new()
    };
    let converted_fx_ids = fx_service
        .map(|fx| {
            fx_pairs_converted_without_quotes(&failing_assets, &quoted_ids, |from, to| {
                fx.get_latest_exchange_rate(from, to).is_ok()
            })
        })
        .unwrap_or_default();

    let asset_map: HashMap<String, (String, QuoteMode)> = failing_assets
        .into_iter()
        .map(|a| {
            (
                a.id.clone(),
                (a.display_code.clone().unwrap_or_default(), a.quote_mode),
            )
        })
        .collect();

    // Convert to QuoteSyncErrorInfo, filtering out manual pricing assets and
    // states whose asset is gone: nothing syncs them, and the position status
    // update deletes them.
    sync_states_with_errors
        .into_iter()
        .filter_map(|(s, turned_off_provider)| {
            let (symbol, quote_mode) = asset_map.get(&s.asset_id).cloned()?;

            // Skip assets with manual pricing - they don't need quote syncing
            if quote_mode == QuoteMode::Manual || converted_fx_ids.contains(&s.asset_id) {
                return None;
            }

            let market_value = holding_market_values
                .get(&s.asset_id)
                .copied()
                .unwrap_or(0.0);
            // Asset has synced before if it has any quotes
            let has_synced_before = latest_quote_times.contains_key(&s.asset_id);

            Some(QuoteSyncErrorInfo {
                asset_id: s.asset_id,
                symbol,
                error_count: s.error_count,
                last_error: s.last_error,
                market_value,
                has_synced_before,
                turned_off_provider,
            })
        })
        .collect()
}

/// Suppress unsupported direct crosses only when they have never had a quote
/// and the converter can resolve them through stored rates.
fn fx_pairs_converted_without_quotes(
    assets: &[Asset],
    quoted_ids: &HashSet<String>,
    converts: impl Fn(&str, &str) -> bool,
) -> HashSet<String> {
    assets
        .iter()
        .filter(|asset| asset.kind == AssetKind::Fx && !quoted_ids.contains(&asset.id))
        .filter_map(|asset| {
            let from = normalize_currency_code(asset.instrument_symbol.as_deref()?.trim())
                .to_ascii_uppercase();
            let to = normalize_currency_code(asset.quote_ccy.trim()).to_ascii_uppercase();
            (!from.is_empty() && !to.is_empty() && converts(&from, &to)).then(|| asset.id.clone())
        })
        .collect()
}

/// Health check that detects quote sync failures.
///
/// This check identifies assets that have repeated sync errors,
/// which may indicate provider issues, invalid symbols, or network problems.
pub struct QuoteSyncCheck;

impl QuoteSyncCheck {
    /// Creates a new quote sync check.
    pub fn new() -> Self {
        Self
    }

    /// Analyzes sync states for recurring errors.
    ///
    /// This is the core logic, exposed for testing and direct use.
    pub fn analyze(
        &self,
        sync_errors: &[QuoteSyncErrorInfo],
        ctx: &HealthContext,
    ) -> Vec<HealthIssue> {
        let mut issues = Vec::new();

        if sync_errors.is_empty() {
            return issues;
        }

        // Categorize by error count severity:
        //   1-5 failures: warning (visible immediately so health center
        //     matches the toast notification the user just saw)
        //   6+ failures: error (persistent issue)
        let warning_threshold = 1;
        let error_threshold = 6;

        // An asset whose preferred provider is off cannot be priced by it, so it
        // is reported at once, grouped by that provider.
        let mut by_turned_off_provider: BTreeMap<&str, Vec<&QuoteSyncErrorInfo>> = BTreeMap::new();
        let mut other_errors = Vec::new();
        for error in sync_errors {
            match &error.turned_off_provider {
                Some(provider) => by_turned_off_provider
                    .entry(provider.id.as_str())
                    .or_default()
                    .push(error),
                None => other_errors.push(error),
            }
        }
        for errors in by_turned_off_provider.values() {
            issues.push(turned_off_provider_issue(errors, ctx));
        }

        let warning_errors: Vec<_> = other_errors
            .iter()
            .copied()
            .filter(|e| e.error_count >= warning_threshold && e.error_count < error_threshold)
            .collect();

        let persistent_errors: Vec<_> = other_errors
            .iter()
            .copied()
            .filter(|e| e.error_count >= error_threshold)
            .collect();

        // Calculate market value impact
        let warning_mv: f64 = warning_errors.iter().map(|e| e.market_value).sum();
        let error_mv: f64 = persistent_errors.iter().map(|e| e.market_value).sum();

        // Emit error-level issue for persistent sync failures
        if !persistent_errors.is_empty() {
            let mv_pct = ctx.affected_mv_pct(error_mv);

            // Escalate to Critical if MV% exceeds threshold
            let severity = if mv_pct.is_some_and(|pct| pct > ctx.config.mv_escalation_threshold) {
                Severity::Critical
            } else {
                Severity::Error
            };

            let count = persistent_errors.len();
            let title = if count == 1 {
                format!("Quotes sync failing for {}", persistent_errors[0].symbol)
            } else {
                format!("Quotes sync failing for {} assets", count)
            };

            // Build details with error messages
            let details = build_error_details(&persistent_errors);
            let asset_ids: Vec<String> = persistent_errors
                .iter()
                .map(|e| e.asset_id.clone())
                .collect();
            let affected_items: Vec<AffectedItem> = persistent_errors
                .iter()
                .map(|e| AffectedItem::asset(&e.asset_id, &e.symbol))
                .collect();
            let data_hash = compute_data_hash(&asset_ids, severity);

            issues.push(
                HealthIssue::builder()
                    .id(format!("quote_sync:error:{}", data_hash))
                    .severity(severity)
                    .category(HealthCategory::PriceStaleness)
                    .code("quote_sync_error")
                    .param("count", count as u32)
                    .param("symbol", persistent_errors[0].symbol.clone())
                    .title(title)
                    .message(
                        "These assets have repeatedly failed to sync prices. Check the symbols or data provider settings.",
                    )
                    .affected_count(count as u32)
                    .affected_mv_pct(mv_pct)
                    .affected_items(affected_items)
                    .fix_action(FixAction::retry_sync(asset_ids))
                    .navigate_action(NavigateAction::to_market_data())
                    .diagnostics(vec![quote_sync_diagnostic(&persistent_errors)])
                    .details(details)
                    .data_hash(data_hash)
                    .build(),
            );
        }

        // Emit warning-level issue for recent sync failures
        if !warning_errors.is_empty() {
            let mv_pct = ctx.affected_mv_pct(warning_mv);

            let count = warning_errors.len();
            let title = if count == 1 {
                format!("Sync issues for {}", warning_errors[0].symbol)
            } else {
                format!("Sync issues for {} assets", count)
            };

            let details = build_error_details(&warning_errors);
            let asset_ids: Vec<String> =
                warning_errors.iter().map(|e| e.asset_id.clone()).collect();
            let affected_items: Vec<AffectedItem> = warning_errors
                .iter()
                .map(|e| AffectedItem::asset(&e.asset_id, &e.symbol))
                .collect();
            let data_hash = compute_data_hash(&asset_ids, Severity::Warning);

            issues.push(
                HealthIssue::builder()
                    .id(format!("quote_sync:warning:{}", data_hash))
                    .severity(Severity::Warning)
                    .category(HealthCategory::PriceStaleness)
                    .code("quote_sync_warning")
                    .param("count", count as u32)
                    .param("symbol", warning_errors[0].symbol.clone())
                    .title(title)
                    .message(
                        "Some assets are having trouble syncing prices. This may resolve automatically.",
                    )
                    .affected_count(count as u32)
                    .affected_mv_pct(mv_pct)
                    .affected_items(affected_items)
                    .fix_action(FixAction::retry_sync(asset_ids))
                    .diagnostics(vec![quote_sync_diagnostic(&warning_errors)])
                    .details(details)
                    .data_hash(data_hash)
                    .build(),
            );
        }

        issues
    }
}

/// Builds a diagnostic for a group of quote-sync failures. Assets that have
/// never returned a quote are classified as a symbol/provider problem
/// (`INVALID_SYMBOL_OR_PROVIDER`); assets that synced before are a transient/
/// provider sync failure (`QUOTE_SYNC_FAILED`). Evidence carries the failure
/// count and (truncated) last provider error.
fn quote_sync_diagnostic(errors: &[&QuoteSyncErrorInfo]) -> HealthDiagnostic {
    let never_synced = errors.iter().all(|e| !e.has_synced_before);
    let (code, message_key, title, explanation) = if never_synced {
        (
            "INVALID_SYMBOL_OR_PROVIDER",
            "invalid_symbol_or_provider",
            "Symbol or provider problem",
            "These assets have never returned a quote, which usually means the symbol is \
             unresolved or the configured data provider can't price them. Check the symbol and \
             provider in Market Data settings.",
        )
    } else {
        (
            "QUOTE_SYNC_FAILED",
            "quote_sync_failed",
            "Price sync failing",
            "These assets have failed to sync a quote. This may be a temporary \
             provider issue, or the symbol/provider may need correcting.",
        )
    };

    let asset_ids: Vec<String> = errors.iter().map(|e| e.asset_id.clone()).collect();
    with_failure_evidence(
        HealthDiagnostic::new(code, title, explanation)
            .domain(DiagnosticDomain::MarketData)
            .message_key(message_key),
        errors,
    )
    .fix(true, FixAction::retry_sync(asset_ids))
    .navigate(false, NavigateAction::to_market_data())
}

/// Builds the issue for assets whose preferred provider is turned off, with
/// Market data settings as the primary action and a retry as the secondary.
fn turned_off_provider_issue(errors: &[&QuoteSyncErrorInfo], ctx: &HealthContext) -> HealthIssue {
    let provider = errors[0]
        .turned_off_provider
        .as_ref()
        .expect("errors are grouped by their turned-off provider");
    let mv: f64 = errors.iter().map(|e| e.market_value).sum();
    let mv_pct = ctx.affected_mv_pct(mv);
    let severity = if mv_pct.is_some_and(|pct| pct > ctx.config.mv_escalation_threshold) {
        Severity::Critical
    } else {
        Severity::Error
    };

    let count = errors.len();
    let name = &provider.name;
    let title = if count == 1 {
        format!("{name} is turned off for {}", errors[0].symbol)
    } else {
        format!("{name} is turned off for {count} assets")
    };
    let asset_ids: Vec<String> = errors.iter().map(|e| e.asset_id.clone()).collect();
    let affected_items: Vec<AffectedItem> = errors
        .iter()
        .map(|e| AffectedItem::asset(&e.asset_id, &e.symbol))
        .collect();
    let data_hash = compute_data_hash(&asset_ids, severity);
    let diagnostic = with_failure_evidence(
        HealthDiagnostic::new(
            "PREFERRED_PROVIDER_TURNED_OFF",
            format!("{name} is turned off"),
            format!(
                "Price sync failed. The preferred provider, {name}, is currently turned off. \
                 Turn it on under Add provider in Market data settings, then retry."
            ),
        )
        .domain(DiagnosticDomain::MarketData)
        .message_key("preferred_provider_turned_off")
        .param("provider", name.clone())
        .param("providerId", provider.id.clone()),
        errors,
    )
    .navigate(true, NavigateAction::to_market_data())
    .fix(false, FixAction::retry_sync(asset_ids));

    HealthIssue::builder()
        .id(format!("quote_sync:provider_off:{}:{}", provider.id, data_hash))
        .severity(severity)
        .category(HealthCategory::PriceStaleness)
        .code("quote_sync_provider_off")
        .param("count", count as u32)
        .param("symbol", errors[0].symbol.clone())
        .param("provider", name.clone())
        .param("providerId", provider.id.clone())
        .title(title)
        .message(format!(
            "Price sync failed. The preferred provider, {name}, is currently turned off. Turn it on under Add provider in Market data settings, then retry."
        ))
        .affected_count(count as u32)
        .affected_mv_pct(mv_pct)
        .affected_items(affected_items)
        .diagnostics(vec![diagnostic])
        .details(build_error_details(errors))
        .data_hash(data_hash)
        .build()
}

/// Adds each failing asset as an entity, with its failure count and (truncated)
/// last provider error as evidence.
fn with_failure_evidence(
    mut diagnostic: HealthDiagnostic,
    errors: &[&QuoteSyncErrorInfo],
) -> HealthDiagnostic {
    for error in errors {
        let asset_route = format!(
            "/holdings/{}?tab=quotes&healthContext=price",
            urlencoding::encode(&error.asset_id)
        );
        let last_error = error
            .last_error
            .as_deref()
            .map(|message| {
                let truncated: String = message.chars().take(80).collect();
                format!(" — {truncated}")
            })
            .unwrap_or_default();
        let value = format!("{} failure(s){}", error.error_count, last_error);
        diagnostic = diagnostic
            .entity(
                HealthEntityRef::new("asset", error.asset_id.clone())
                    .label(error.symbol.clone())
                    .route(asset_route.clone()),
            )
            .evidence(Evidence::new(error.symbol.clone(), value).with_route(asset_route));
    }
    diagnostic
}

impl Default for QuoteSyncCheck {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HealthCheck for QuoteSyncCheck {
    fn id(&self) -> &'static str {
        "quote_sync"
    }

    fn category(&self) -> HealthCategory {
        HealthCategory::PriceStaleness
    }

    async fn run(&self, _ctx: &HealthContext) -> Result<Vec<HealthIssue>> {
        // The service will call analyze() directly with the data it gathers
        Ok(Vec::new())
    }
}

/// Builds a details string from error info.
fn build_error_details(errors: &[&QuoteSyncErrorInfo]) -> String {
    let mut lines = Vec::new();
    for (i, error) in errors.iter().take(5).enumerate() {
        let error_msg = error.last_error.as_deref().unwrap_or("Unknown error");
        lines.push(format!(
            "{}. {} - {} failures: {}",
            i + 1,
            error.symbol,
            error.error_count,
            truncate_error(error_msg)
        ));
    }
    if errors.len() > 5 {
        lines.push(format!("... and {} more", errors.len() - 5));
    }
    lines.join("\n")
}

/// Truncates an error message to a reasonable length.
fn truncate_error(msg: &str) -> &str {
    if msg.len() > 80 {
        &msg[..msg.floor_char_boundary(80)]
    } else {
        msg
    }
}

/// Computes a data hash for issue identity and change detection.
fn compute_data_hash(asset_ids: &[String], severity: Severity) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    let mut sorted_ids = asset_ids.to_vec();
    sorted_ids.sort();
    for id in &sorted_ids {
        id.hash(&mut hasher);
    }
    severity.as_str().hash(&mut hasher);

    format!("{:x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::model::{ActionRef, HealthConfig};

    #[test]
    fn only_unquoted_fx_pairs_with_a_working_route_are_suppressed() {
        use crate::assets::AssetKind;
        let asset = |id: &str, kind, from: &str| Asset {
            id: id.into(),
            kind,
            instrument_symbol: Some(from.into()),
            quote_ccy: "AED".into(),
            ..Default::default()
        };
        let assets = vec![
            asset("unsupported", AssetKind::Fx, "cop"),
            asset("quoted", AssetKind::Fx, "COP"),
            asset("missing", AssetKind::Fx, "XYZ"),
            asset("security", AssetKind::Investment, "COP"),
        ];
        let quoted = HashSet::from(["quoted".to_string()]);
        let suppressed = fx_pairs_converted_without_quotes(&assets, &quoted, |from, to| {
            from == "COP" && to == "AED"
        });
        assert_eq!(suppressed, HashSet::from(["unsupported".to_string()]));
    }

    #[test]
    fn test_no_errors_no_issues() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues = check.analyze(&[], &ctx);
        assert!(issues.is_empty());
    }

    #[test]
    fn test_low_error_count_shows_warning() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // One failure should show as a warning (matches toast behavior).
        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:AAPL:XNAS".to_string(),
            symbol: "AAPL".to_string(),
            error_count: 1,
            last_error: Some("Network timeout".to_string()),
            market_value: 10_000.0,
            has_synced_before: true,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);

        // Synced-before failures classify as a transient sync failure, and the
        // evidence surfaces the failure count + provider error.
        let diagnostics = issues[0].diagnostics.as_ref().expect("diagnostics");
        assert_eq!(diagnostics[0].code, "QUOTE_SYNC_FAILED");
        assert_eq!(
            diagnostics[0].message_key.as_deref(),
            Some("quote_sync_failed")
        );
        assert!(!diagnostics[0].explanation.contains("repeatedly"));
        assert!(diagnostics[0].evidence[0].value.contains("Network timeout"));
    }

    #[test]
    fn test_never_synced_classifies_as_invalid_symbol_or_provider() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:BADSYM:XNAS".to_string(),
            symbol: "BADSYM".to_string(),
            error_count: 3,
            last_error: Some("Symbol not found".to_string()),
            market_value: 0.0,
            has_synced_before: false,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        let diagnostics = issues[0].diagnostics.as_ref().expect("diagnostics");
        assert_eq!(diagnostics[0].code, "INVALID_SYMBOL_OR_PROVIDER");
        assert_eq!(
            diagnostics[0].message_key.as_deref(),
            Some("invalid_symbol_or_provider")
        );
        // Retry is the primary fix; market-data settings is the secondary nav.
        assert!(diagnostics[0].actions[0].primary);
    }

    #[test]
    fn test_warning_threshold() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // 3 failures - at warning threshold (for assets that have synced before)
        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:AAPL:XNAS".to_string(),
            symbol: "AAPL".to_string(),
            error_count: 3,
            last_error: Some("Provider error".to_string()),
            market_value: 10_000.0,
            has_synced_before: true,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
    }

    #[test]
    fn test_error_threshold() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // 6 failures - at error threshold (for assets that have synced before)
        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:AAPL:XNAS".to_string(),
            symbol: "AAPL".to_string(),
            error_count: 6,
            last_error: Some("Symbol not found".to_string()),
            market_value: 10_000.0,
            has_synced_before: true,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
    }

    #[test]
    fn test_never_synced_low_errors_shows_warning() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // Never synced with 1 error — should show as warning so health center
        // matches the toast notification
        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:GOOGL:XTSE".to_string(),
            symbol: "GOOGL".to_string(),
            error_count: 1,
            last_error: Some("Symbol not found".to_string()),
            market_value: 0.0,
            has_synced_before: false,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
    }

    #[test]
    fn test_never_synced_high_errors_detected() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // Never synced but 8 consecutive failures — persistent issue, should flag
        let sync_errors = vec![QuoteSyncErrorInfo {
            asset_id: "SEC:XEQ:XNAS".to_string(),
            symbol: "XEQ".to_string(),
            error_count: 8,
            last_error: Some("Symbol not found".to_string()),
            market_value: 0.0,
            has_synced_before: false,
            turned_off_provider: None,
        }];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
    }

    #[test]
    fn test_multiple_severities() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let sync_errors = vec![
            QuoteSyncErrorInfo {
                asset_id: "SEC:AAPL:XNAS".to_string(),
                symbol: "AAPL".to_string(),
                error_count: 3, // warning (has synced before)
                last_error: Some("Network timeout".to_string()),
                market_value: 5_000.0,
                has_synced_before: true,
                turned_off_provider: None,
            },
            QuoteSyncErrorInfo {
                asset_id: "SEC:MSFT:XNAS".to_string(),
                symbol: "MSFT".to_string(),
                error_count: 10, // error (has synced before)
                last_error: Some("Symbol delisted".to_string()),
                market_value: 15_000.0,
                has_synced_before: true,
                turned_off_provider: None,
            },
        ];

        let issues = check.analyze(&sync_errors, &ctx);
        assert_eq!(issues.len(), 2);

        // Should have one warning and one error
        let has_warning = issues.iter().any(|i| i.severity == Severity::Warning);
        let has_error = issues.iter().any(|i| i.severity == Severity::Error);
        assert!(has_warning);
        assert!(has_error);
    }

    fn failure(id: &str, error_count: i32, provider: Option<&str>) -> QuoteSyncErrorInfo {
        QuoteSyncErrorInfo {
            asset_id: id.to_string(),
            symbol: id.to_string(),
            error_count,
            last_error: Some("Provider error".to_string()),
            market_value: 1_000.0,
            has_synced_before: false,
            turned_off_provider: provider.map(|name| TurnedOffProvider {
                id: name.to_ascii_uppercase(),
                name: name.to_string(),
            }),
        }
    }

    #[test]
    fn turned_off_preferred_provider_is_named_and_points_to_settings() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // One failure is enough: the preferred provider cannot be used while off.
        let issues = check.analyze(&[failure("119551", 1, Some("AMFI"))], &ctx);

        assert_eq!(issues.len(), 1);
        let issue = &issues[0];
        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.code.as_deref(), Some("quote_sync_provider_off"));
        assert_eq!(issue.title, "AMFI is turned off for 119551");
        assert!(issue.message.contains("Add provider"));
        assert!(!issue.message.contains("resolve automatically"));
        let diagnostic = &issue.diagnostics.as_ref().expect("diagnostics")[0];
        assert_eq!(diagnostic.code, "PREFERRED_PROVIDER_TURNED_OFF");
        assert_eq!(
            diagnostic.message_key.as_deref(),
            Some("preferred_provider_turned_off")
        );
        assert_eq!(diagnostic.params["provider"], "AMFI");
        assert_eq!(diagnostic.params["providerId"], "AMFI");
        assert!(!diagnostic.explanation.contains("temporary"));
        let primary = diagnostic
            .actions
            .iter()
            .find(|action| action.primary)
            .expect("primary action");
        assert!(matches!(primary.action, ActionRef::Navigate { .. }));
        assert!(diagnostic
            .actions
            .iter()
            .any(|action| !action.primary && matches!(action.action, ActionRef::Fix { .. })));
    }

    #[test]
    fn turned_off_providers_get_one_issue_each_and_other_failures_keep_theirs() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues = check.analyze(
            &[
                failure("fund_a", 2, Some("AMFI")),
                failure("fund_b", 7, Some("AMFI")),
                failure("moex_share", 1, Some("MOEX")),
                failure("stock", 2, None),
            ],
            &ctx,
        );

        let titles: Vec<&str> = issues.iter().map(|issue| issue.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "AMFI is turned off for 2 assets",
                "MOEX is turned off for moex_share",
                "Sync issues for stock",
            ]
        );
        assert_eq!(issues[0].affected_count, 2);
    }

    #[test]
    fn turned_off_provider_issue_escalates_by_affected_value() {
        let check = QuoteSyncCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 1_000.0);

        let issues = check.analyze(&[failure("119551", 1, Some("AMFI"))], &ctx);

        assert_eq!(issues[0].severity, Severity::Critical);
    }

    #[test]
    fn test_truncate_error_non_ascii() {
        // 81 bytes, with byte 80 inside the 'é'
        let msg = format!("{}é", "x".repeat(79));
        assert_eq!(truncate_error(&msg), "x".repeat(79));
    }
}
