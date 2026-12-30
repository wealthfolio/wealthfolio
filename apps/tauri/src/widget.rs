//! Home-screen and desktop widget snapshot (iOS and macOS).
//!
//! After each portfolio update the app writes a small, totals-only snapshot
//! into the App Group folder that the WidgetKit extension reads. The widget
//! never opens the database. Each section comes from the same reads as the
//! screen it mirrors (Dashboard, Net Worth, Spending), so the numbers agree.
//! Other platforms write nothing.
//!
//! The file isn't encrypted, even when the database is, so it exists only while
//! the user has at least one of the widgets.
//!
//! The top holdings carry symbols, names, today's change and logos, but no
//! amounts or quantities.

use std::sync::Mutex;

use base64::Engine;
use chrono::{
    DateTime, Datelike, Days, DurationRound, Months, NaiveDate, NaiveTime, TimeZone, Utc,
};
use rust_decimal::{prelude::ToPrimitive, Decimal};
use serde::Serialize;
use tauri::AppHandle;
use wealthfolio_core::{
    accounts::AccountPurpose,
    assets::InstrumentType,
    entity_images::{EntityImageKey, EntityImageOwner, EntityImageRole},
    holdings::{Holding, HoldingType, Instrument},
    performance::{PerformanceResult, PerformanceSummaryProfile, PerformanceSummaryStatus},
    portfolios::AccountScope,
    quotes::DATA_SOURCE_AMFI,
    utils::{
        occ_symbol::parse_occ_symbol,
        time_utils::{parse_user_timezone_or_default, user_today},
    },
    valuation::{CurrentValuationResponse, DailyAccountValuation},
};
use wealthfolio_spending::analytics::{DayBucket, ReportRequest};

use crate::{
    commands::portfolio::{
        current_valuation_for_scope, get_holdings_for_filter, historical_valuations_for_scope,
        performance_summary_for_scope,
    },
    context::ServiceContext,
};

/// Bumped when the snapshot's shape changes; the widget ignores other versions.
const SNAPSHOT_VERSION: u32 = 3;
/// Holdings shown by the Top Holdings widget's largest size.
const TOP_HOLDINGS: usize = 6;
/// The lines cover the app's "1M" period: one calendar month back to today.
fn month_ago(today: NaiveDate) -> NaiveDate {
    today.checked_sub_months(Months::new(1)).unwrap_or(today)
}

/// The last snapshot's `publish_key` (`""` after a clear), so an unchanged
/// snapshot neither rewrites the file nor spends WidgetKit's reload budget.
static LAST_PUBLISHED: Mutex<Option<String>> = Mutex::new(None);

/// One publish at a time, build to write: a portfolio update and a foreground
/// refresh can overlap, and the later build must also be the later write.
static PUBLISHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetSnapshot {
    pub version: u32,
    pub currency: String,
    /// The app's "Gain and loss colours" setting (`green-up`, `red-up`,
    /// `red-up-blue-down`), so the widget colours changes as the app does.
    pub gain_colors: String,
    pub as_of: DateTime<Utc>,
    pub investments: Option<InvestmentsSection>,
    pub net_worth: Option<NetWorthSection>,
    pub spending: Option<SpendingSection>,
    /// The Dashboard's Top Holdings, largest first.
    pub top_holdings: Vec<TopHolding>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopHolding {
    /// As the Dashboard labels it: an option's underlying, an Indian fund
    /// scheme's name, else the symbol before any exchange suffix.
    pub symbol: String,
    pub name: Option<String>,
    /// A fraction: 0.0123 is 1.23%.
    pub day_change_percent: Option<f64>,
    /// A PNG, base64-encoded: the asset's custom logo, else the bundled one.
    pub logo: Option<String>,
}

/// The Dashboard headline: current total and its 1D change.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentsSection {
    /// `None` when a price or exchange rate is missing: the app shows N/A.
    pub total: Option<f64>,
    pub day_change: Option<f64>,
    /// A fraction: 0.0123 is 1.23%.
    pub day_change_percent: Option<f64>,
    pub history: Vec<HistoryPoint>,
}

/// The Net Worth page headline over its "1M" period.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetWorthSection {
    /// `None` when a price or exchange rate is missing: the app shows N/A.
    pub total: Option<f64>,
    /// Change from the first to the last point of `history`, as the page shows it.
    pub change: Option<f64>,
    /// A fraction, only for a positive start and a nonnegative end, as on the page.
    pub change_percent: Option<f64>,
    pub history: Vec<HistoryPoint>,
}

/// This calendar month on the Spending tab.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendingSection {
    pub spent: f64,
    /// Every day of the month; days after today carry `None`.
    pub days: Vec<SpendingDay>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendingDay {
    pub date: NaiveDate,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    pub date: NaiveDate,
    pub value: f64,
}

fn display_value(value: Decimal) -> f64 {
    value.to_f64().unwrap_or_default()
}

/// The return the Dashboard shows, in the method the person chose. A port of
/// `presentReturnViews` in `apps/frontend/src/lib/performance.ts`: return on
/// cost, then the other method, stand in when the chosen one is unavailable.
fn presented_return(result: &PerformanceResult, return_metric: &str) -> Option<Decimal> {
    let returns = &result.returns;
    let (chosen, other) = if return_metric == "twr" {
        (&returns.twr, &returns.money_weighted)
    } else {
        (&returns.money_weighted, &returns.twr)
    };
    chosen
        .period
        .or(returns.return_on_cost.period)
        .or(other.period)
}

/// Shapes the Dashboard's reads. `None` when there are no accounts.
fn investments_from_parts(
    current: &CurrentValuationResponse,
    day: Option<&PerformanceResult>,
    day_start: NaiveDate,
    return_metric: &str,
    history: &[DailyAccountValuation],
) -> Option<InvestmentsSection> {
    let summary = &current.summary;
    if summary.account_count == 0 {
        return None;
    }
    // Same rules as the Dashboard: no total, gain or return while a value in
    // the period is incomplete, and no line point for an incomplete day.
    let complete = summary.value_status.is_complete();
    let day = day.filter(|_| {
        complete
            && history
                .iter()
                .filter(|point| point.valuation_date >= day_start)
                .all(|point| point.value_status.is_complete())
    });
    let day_change = day
        .map(|result| &result.summary)
        .filter(|s| s.amount_status == PerformanceSummaryStatus::Complete)
        .and_then(|s| s.amount)
        .map(display_value);
    let day_change_percent = day
        .and_then(|result| presented_return(result, return_metric))
        .map(display_value);
    let history = history
        .iter()
        .filter(|point| point.value_status.is_complete())
        .map(|point| HistoryPoint {
            date: point.valuation_date,
            value: display_value(point.total_value_base),
        })
        .collect();

    Some(InvestmentsSection {
        total: complete.then(|| display_value(summary.total_value_base)),
        day_change,
        day_change_percent,
        history,
    })
}

/// Shapes the Net Worth page's reads. `None` when nothing is tracked.
/// `total` is `None` while the valuation is incomplete.
fn net_worth_from_parts(
    total: Option<Decimal>,
    has_balance: bool,
    history: Vec<HistoryPoint>,
) -> Option<NetWorthSection> {
    // A profile emptied this month still shows its zero and the drop to it.
    if !has_balance && history.iter().all(|point| point.value == 0.0) {
        return None;
    }
    let (change, change_percent) = match (history.first(), history.last()) {
        (Some(first), Some(last)) if history.len() >= 2 => {
            // The Net Worth page's rule: a percent needs a start of at least
            // 1 that is positive, and an end that isn't negative. From ten times
            // up the page shows a multiple, which the widget leaves out.
            let change = last.value - first.value;
            let percent = (first.value >= 1.0 && last.value >= 0.0)
                .then(|| change / first.value)
                .filter(|percent| percent.abs() < 10.0);
            (Some(change), percent)
        }
        _ => (None, None),
    };
    Some(NetWorthSection {
        total: total.map(display_value),
        change,
        change_percent,
        history,
    })
}

/// Every day of `today`'s month, with the report's outflow up to today.
fn spending_from_parts(spent: f64, by_day: &[DayBucket], today: NaiveDate) -> SpendingSection {
    let first = today.with_day(1).unwrap_or(today);
    let days = first
        .iter_days()
        .take_while(|date| date.month() == first.month())
        .map(|date| SpendingDay {
            date,
            amount: (date <= today).then(|| {
                let key = date.to_string();
                by_day
                    .iter()
                    .filter(|bucket| bucket.date == key)
                    // A fold from 0.0: an empty f64 `sum()` is -0.0.
                    .fold(0.0, |total, bucket| total + bucket.outflow)
            }),
        })
        .collect();
    SpendingSection { spent, days }
}

/// The Dashboard's Top Holdings: no cash or alternative assets, largest value
/// first.
fn pick_top_holdings(holdings: &[Holding]) -> Vec<&Holding> {
    let mut picked: Vec<&Holding> = holdings
        .iter()
        .filter(|holding| holding.holding_type != HoldingType::Cash)
        .filter(|holding| {
            !holding
                .asset_kind
                .as_ref()
                .is_some_and(|kind| kind.is_alternative())
        })
        .collect();
    picked.sort_by_key(|holding| std::cmp::Reverse(holding.market_value.base.unwrap_or_default()));
    picked.truncate(TOP_HOLDINGS);
    picked
}

/// The Dashboard row's label for a symbol.
fn holding_label(symbol: &str) -> String {
    match parse_occ_symbol(symbol) {
        Ok(option) => option.underlying,
        Err(_) => symbol.split('.').next().unwrap_or(symbol).to_string(),
    }
}

/// An Indian mutual fund's symbol is a bare scheme number, so the Dashboard
/// shows its name instead (`getSchemeFundLabels` in `top-holdings.tsx`).
fn is_fund_scheme(instrument: &Instrument) -> bool {
    instrument.preferred_provider.as_deref() == Some(DATA_SOURCE_AMFI)
        && instrument.exchange_mic.as_deref().unwrap_or("").is_empty()
        && !instrument.symbol.is_empty()
        && instrument.symbol.chars().all(|c| c.is_ascii_digit())
}

/// Bundled logo pack filenames for an asset, best match first.
///
/// A port of `resolveTickerLogoFilenames` in `packages/ui/src/lib/ticker-logo.ts`;
/// keep the two in step. The tests below repeat that function's own cases.
fn ticker_logo_filenames(symbol: &str, exchange_mic: Option<&str>, crypto: bool) -> Vec<String> {
    let normalized = symbol.trim().to_uppercase();
    let allowed = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || "$^._:-".contains(c);
    if normalized.is_empty()
        || normalized.contains("..")
        || normalized.contains('/')
        || normalized.contains('\\')
        || !normalized.chars().all(allowed)
    {
        return Vec::new();
    }
    let file_symbol = |value: &str| {
        let mut out = String::with_capacity(value.len());
        for c in value.chars() {
            let c = if ".^_:".contains(c) { '-' } else { c };
            if !(c == '-' && out.ends_with('-')) {
                out.push(c);
            }
        }
        out
    };
    // `^(.*)-([A-Z0-9]{4})$`: a symbol already carrying its market code.
    let market_suffix = |value: &str| {
        value
            .rsplit_once('-')
            .filter(|(_, mic)| {
                mic.len() == 4
                    && mic
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            })
            .map(|(bare, _)| bare.to_string())
    };
    let mut names = Vec::new();
    if crypto {
        names.push(format!("crypto/{}", file_symbol(&normalized)));
        // `^(.+)-([A-Z]{3,5})$`: a pair such as BTC-USD.
        if let Some((base, _)) = normalized.rsplit_once('-').filter(|(base, quote)| {
            !base.is_empty()
                && (3..=5).contains(&quote.len())
                && quote.chars().all(|c| c.is_ascii_uppercase())
        }) {
            names.push(format!("crypto/{}", file_symbol(base)));
        }
    } else {
        let exact = if market_suffix(&normalized).is_some() {
            normalized.clone()
        } else {
            let mic = exchange_mic
                .map(|mic| mic.trim().to_uppercase())
                .filter(|mic| mic.len() == 4 && mic.chars().all(|c| c.is_ascii_alphanumeric()));
            match mic {
                Some(mic) => format!("{}-{mic}", file_symbol(&normalized)),
                None => file_symbol(&normalized),
            }
        };
        names.push(exact.clone());
        // Provider suffixes such as `.TO` map to the pack's market codes.
        if let Some((base, suffix)) = normalized
            .rsplit_once('.')
            .filter(|(base, suffix)| !base.is_empty() && !suffix.is_empty())
        {
            let mic = match suffix {
                "AS" => Some("XAMS"),
                "AX" => Some("XASX"),
                "DE" => Some("XETR"),
                "L" => Some("XLON"),
                "NZ" => Some("XNZE"),
                "PA" => Some("XPAR"),
                "T" => Some("XTKS"),
                "TO" => Some("XTSE"),
                _ => None,
            };
            let base = file_symbol(base);
            if let (Some(mic), false) = (mic, base.is_empty()) {
                names.push(format!("{base}-{mic}"));
                names.push(base);
            }
        }
        names.push(market_suffix(&exact).unwrap_or_else(|| file_symbol(&normalized)));
    }
    let mut unique = Vec::new();
    for name in names {
        if !name.is_empty() && !unique.contains(&name) {
            unique.push(name);
        }
    }
    unique
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The asset's custom logo, else its bundled one. Tauri answers a missing
/// bundled file with `index.html`, so only real PNGs count.
fn holding_logo(
    app_handle: &AppHandle,
    context: &ServiceContext,
    holding: &Holding,
) -> Option<String> {
    let instrument = holding.instrument.as_ref()?;
    let custom = EntityImageKey::new(
        EntityImageOwner::Asset,
        &instrument.id,
        EntityImageRole::Logo,
    )
    .and_then(|key| context.entity_image_service().get_image(&key));
    if let Ok(Some(logo)) = custom {
        return Some(logo.data_base64);
    }
    let symbol = parse_occ_symbol(&instrument.symbol)
        .map(|option| option.underlying)
        .unwrap_or_else(|_| instrument.symbol.clone());
    let crypto = instrument.instrument_type == Some(InstrumentType::Crypto);
    let resolver = app_handle.asset_resolver();
    ticker_logo_filenames(&symbol, instrument.exchange_mic.as_deref(), crypto)
        .into_iter()
        .find_map(|name| {
            resolver
                .get(format!("/ticker-logos/{name}.png"))
                .filter(|asset| asset.bytes().starts_with(PNG_SIGNATURE))
        })
        .map(|asset| base64::engine::general_purpose::STANDARD.encode(asset.bytes()))
}

async fn build_top_holdings(app_handle: &AppHandle, context: &ServiceContext) -> Vec<TopHolding> {
    // Fails when an account's holdings are withheld, where the Dashboard hides
    // the list too: a ranking of the rest would mislead.
    let Ok(holdings) = get_holdings_for_filter(context, AccountScope::All, false).await else {
        return Vec::new();
    };
    pick_top_holdings(&holdings)
        .into_iter()
        .filter_map(|holding| {
            let instrument = holding.instrument.as_ref()?;
            let name = instrument
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string);
            let (symbol, name) = match name {
                Some(name) if is_fund_scheme(instrument) => (name, None),
                name => (holding_label(&instrument.symbol), name),
            };
            Some(TopHolding {
                symbol,
                name,
                day_change_percent: holding.day_change_pct.map(display_value),
                logo: holding_logo(app_handle, context, holding),
            })
        })
        .collect()
}

async fn build_investments(
    context: &ServiceContext,
    today: NaiveDate,
    return_metric: &str,
) -> Result<Option<InvestmentsSection>, String> {
    let scope = AccountScope::All;
    let current = current_valuation_for_scope(context, &scope, false).await?;
    // The Dashboard's "1D" period: yesterday to today.
    let day_start = today.checked_sub_days(Days::new(1)).unwrap_or(today);
    let day = performance_summary_for_scope(
        context,
        &scope,
        Some(day_start),
        Some(today),
        PerformanceSummaryProfile::Dashboard,
    )
    .await
    .ok();
    let history = historical_valuations_for_scope(
        context,
        &scope,
        AccountPurpose::Holdings,
        Some(month_ago(today)),
        Some(today),
    )
    .await
    .unwrap_or_default();
    Ok(investments_from_parts(
        &current,
        day.as_ref(),
        day_start,
        return_metric,
        &history,
    ))
}

async fn build_net_worth(
    context: &ServiceContext,
    today: NaiveDate,
) -> Result<Option<NetWorthSection>, String> {
    let service = context.net_worth_service();
    let current = service
        .get_net_worth(today)
        .await
        .map_err(|e| e.to_string())?;
    let mut history = service
        .get_net_worth_history(month_ago(today), today)
        .await
        .unwrap_or_default();
    // The page draws no line and no change across an incomplete day.
    if history
        .iter()
        .any(|point| !point.value_status.is_complete())
    {
        history.clear();
    }
    let history: Vec<HistoryPoint> = history
        .into_iter()
        .map(|point| HistoryPoint {
            date: point.date,
            value: display_value(point.net_worth),
        })
        .collect();
    let has_balance = !current.assets.total.is_zero() || !current.liabilities.total.is_zero();
    let complete = current.value_status.is_complete();
    Ok(net_worth_from_parts(
        complete.then_some(current.net_worth),
        // An incomplete valuation is tracked, even if its known part is zero.
        has_balance || !complete,
        history,
    ))
}

async fn build_spending(
    context: &ServiceContext,
    today: NaiveDate,
    timezone: &str,
) -> Result<Option<SpendingSection>, String> {
    let settings = context
        .spending_settings_service()
        .get()
        .await
        .map_err(|e| e.to_string())?;
    if !settings.enabled || settings.account_ids.is_empty() {
        return Ok(None);
    }
    // The Spending tab's "This month": local midnight on the 1st to the end of
    // today, in the user's timezone. Later-dated entries don't count yet.
    let tz = parse_user_timezone_or_default(timezone);
    let first = today.with_day(1).unwrap_or(today);
    let tomorrow = today.succ_opt().unwrap_or(today);
    let local = |date: NaiveDate| {
        tz.from_local_datetime(&date.and_time(NaiveTime::MIN))
            .earliest()
            .map(|at| at.with_timezone(&Utc))
    };
    let (Some(start), Some(end)) = (local(first), local(tomorrow)) else {
        return Ok(None);
    };
    let end = end - chrono::Duration::milliseconds(1);
    let report = context
        .spending_analytics_service()
        .monthly_report(
            ReportRequest {
                start_date: start.to_rfc3339(),
                end_date: end.to_rfc3339(),
                account_ids: None,
            },
            timezone,
            &context.get_base_currency(),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(Some(spending_from_parts(
        report.current.outflow,
        &report.by_day,
        today,
    )))
}

async fn build_snapshot(
    app_handle: &AppHandle,
    context: &ServiceContext,
) -> Result<Option<WidgetSnapshot>, String> {
    let currency = context.get_base_currency();
    if currency.trim().is_empty() {
        return Ok(None);
    }
    let timezone = context.get_timezone();
    let today = user_today(parse_user_timezone_or_default(&timezone));
    let settings = context
        .settings_service()
        .get_settings()
        .map_err(|e| e.to_string())?;

    // One section failing leaves the others showing.
    let investments = build_investments(context, today, &settings.default_return_metric)
        .await
        .ok()
        .flatten();
    let net_worth = build_net_worth(context, today).await.ok().flatten();
    let spending = build_spending(context, today, &timezone)
        .await
        .ok()
        .flatten();
    if investments.is_none() && net_worth.is_none() && spending.is_none() {
        return Ok(None);
    }
    let top_holdings = if investments.is_some() {
        build_top_holdings(app_handle, context).await
    } else {
        Vec::new()
    };
    Ok(Some(WidgetSnapshot {
        version: SNAPSHOT_VERSION,
        currency,
        gain_colors: settings.gain_colors,
        as_of: Utc::now(),
        investments,
        net_worth,
        spending,
        top_holdings,
    }))
}

/// What decides whether a snapshot is worth publishing. `asOf` changes on every
/// build, so it counts by the hour: an update that changed nothing seldom
/// reloads the widget, yet one on a new day still replaces yesterday's.
fn publish_key(snapshot: &WidgetSnapshot) -> serde_json::Result<String> {
    serde_json::to_string(&WidgetSnapshot {
        as_of: snapshot
            .as_of
            .duration_trunc(chrono::Duration::hours(1))
            .unwrap_or(snapshot.as_of),
        ..snapshot.clone()
    })
}

/// Records `key` as published. False when it equals the last one.
fn mark_published(key: &str) -> bool {
    let Ok(mut last) = LAST_PUBLISHED.lock() else {
        return true;
    };
    if last.as_deref() == Some(key) {
        return false;
    }
    *last = Some(key.to_string());
    true
}

fn forget_published() {
    if let Ok(mut last) = LAST_PUBLISHED.lock() {
        *last = None;
    }
}

/// Rebuilds the snapshot and hands it to the widget. Never fails the caller:
/// the widget is a convenience, and the portfolio update has already finished.
pub async fn publish(app_handle: &AppHandle, context: &ServiceContext) {
    if !platform::available() {
        return;
    }
    let _publishing = PUBLISHING.lock().await;
    match tauri::async_runtime::spawn_blocking(platform::in_use).await {
        Ok(Some(true)) => {}
        Ok(Some(false)) => {
            clear();
            return;
        }
        // No answer: leave the file as it is, and let the next update ask again.
        Ok(None) | Err(_) => return,
    }
    let snapshot = match build_snapshot(app_handle, context).await {
        Ok(snapshot) => snapshot,
        Err(_) => {
            log::warn!("Widget snapshot could not be built");
            return;
        }
    };
    let Some(snapshot) = snapshot else {
        clear();
        return;
    };
    let (Ok(key), Ok(json)) = (publish_key(&snapshot), serde_json::to_string(&snapshot)) else {
        log::warn!("Widget snapshot could not be encoded");
        return;
    };
    if !mark_published(&key) {
        return;
    }
    if !platform::write(&json) {
        log::warn!("Widget snapshot could not be written");
        // Let the next update try again.
        forget_published();
    }
}

/// Removes the snapshot, so a locked or deleted profile shows nothing, and no
/// copy stays behind without a widget to read it.
pub fn clear() {
    if !platform::available() || !mark_published("") {
        return;
    }
    if !platform::clear() {
        log::warn!("Widget snapshot could not be removed");
        forget_published();
    }
}

/// The Swift side is `widgets/WidgetSnapshotBridge.swift`: compiled into
/// the iOS app target, and into the macOS app by `build.rs`.
#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(unsafe_code, reason = "the widget bridge is a C ABI exported by Swift")]
mod platform {
    use std::ffi::{c_char, CString};

    extern "C" {
        fn wf_widget_available() -> i32;
        fn wf_widget_in_use() -> i32;
        fn wf_widget_write_snapshot(json: *const c_char) -> i32;
        fn wf_widget_clear_snapshot() -> i32;
    }

    /// False in builds that have no widgets: macOS builds that aren't signed
    /// for the shared folder, such as development builds, and iOS builds
    /// without the widget extension.
    pub fn available() -> bool {
        // SAFETY: takes no arguments and only reads the app's own signature
        // or bundle.
        unsafe { wf_widget_available() != 0 }
    }

    /// Whether the user has added any of the widgets; `None` when the system
    /// doesn't say. Blocks for up to five seconds.
    pub fn in_use() -> Option<bool> {
        // SAFETY: takes no arguments and only asks WidgetKit.
        match unsafe { wf_widget_in_use() } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn write(json: &str) -> bool {
        let Ok(json) = CString::new(json) else {
            return false;
        };
        // SAFETY: `json` is a NUL-terminated string that outlives the call;
        // Swift copies it before returning.
        unsafe { wf_widget_write_snapshot(json.as_ptr()) == 0 }
    }

    pub fn clear() -> bool {
        // SAFETY: takes no arguments and only touches the App Group folder.
        unsafe { wf_widget_clear_snapshot() == 0 }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
mod platform {
    pub fn available() -> bool {
        false
    }

    pub fn in_use() -> Option<bool> {
        Some(false)
    }

    pub fn write(_json: &str) -> bool {
        true
    }

    pub fn clear() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wealthfolio_core::{
        performance::PerformanceSummary,
        valuation::{CurrentValuationSummary, ValuationStatus},
    };

    fn d(value: &str) -> Decimal {
        value.parse().unwrap()
    }

    fn date(value: &str) -> NaiveDate {
        value.parse().unwrap()
    }

    fn calculated_at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 11, 15, 0, 0).unwrap()
    }

    fn current(total: Decimal, accounts: usize) -> CurrentValuationResponse {
        CurrentValuationResponse {
            summary: CurrentValuationSummary {
                scope_id: "all".into(),
                base_currency: "CAD".into(),
                cash_balance_base: Decimal::ZERO,
                investment_market_value_base: total,
                total_value_base: total,
                holdings_count: 1,
                account_count: accounts,
                currency_split: Vec::new(),
                cash_currency_split: Vec::new(),
                source_data_as_of: None,
                calculated_at: calculated_at(),
                warnings: Vec::new(),
                value_status: ValuationStatus::Complete,
                missing_fx: Vec::new(),
            },
            accounts: Vec::new(),
        }
    }

    fn day(amount: Option<Decimal>, percent: Option<Decimal>, complete: bool) -> PerformanceResult {
        let status = if complete {
            PerformanceSummaryStatus::Complete
        } else {
            PerformanceSummaryStatus::Unavailable
        };
        let mut result = wealthfolio_core::performance::empty_performance_metrics(
            "all",
            "CAD".into(),
            None,
            None,
        );
        result.summary = PerformanceSummary {
            amount,
            amount_status: status,
            ..PerformanceSummary::default()
        };
        result.returns.money_weighted.period = percent;
        result
    }

    fn valuation(on: &str, total: Decimal, status: ValuationStatus) -> DailyAccountValuation {
        DailyAccountValuation {
            id: on.into(),
            account_id: "acc".into(),
            valuation_date: date(on),
            account_currency: "CAD".into(),
            base_currency: "CAD".into(),
            fx_rate_to_base: Decimal::ONE,
            cash_balance: Decimal::ZERO,
            investment_market_value: total,
            total_value: total,
            cost_basis: Decimal::ZERO,
            book_basis: Decimal::ZERO,
            net_contribution: Decimal::ZERO,
            cash_balance_base: Decimal::ZERO,
            investment_market_value_base: total,
            total_value_base: total,
            cost_basis_base: Decimal::ZERO,
            book_basis_base: Decimal::ZERO,
            net_contribution_base: Decimal::ZERO,
            external_inflow_base: Decimal::ZERO,
            external_outflow_base: Decimal::ZERO,
            external_flow_source: Default::default(),
            performance_eligible_value_base: total,
            value_status: status,
            basis_status: Default::default(),
            calculated_at: calculated_at(),
            account_performance: None,
        }
    }

    fn point(on: &str, value: f64) -> HistoryPoint {
        HistoryPoint {
            date: date(on),
            value,
        }
    }

    fn investments(
        current: &CurrentValuationResponse,
        day: Option<&PerformanceResult>,
        history: &[DailyAccountValuation],
    ) -> Option<InvestmentsSection> {
        investments_from_parts(current, day, date("2026-11-10"), "irr", history)
    }

    #[test]
    fn no_accounts_means_no_investments() {
        assert_eq!(investments(&current(Decimal::ZERO, 0), None, &[]), None);
    }

    #[test]
    fn an_incomplete_valuation_has_no_total_or_change() {
        let mut partial = current(d("1250.50"), 2);
        partial.summary.value_status = ValuationStatus::PartialUnpriced;
        let day = day(Some(d("12.5")), Some(d("0.01")), true);
        let section = investments(&partial, Some(&day), &[]).unwrap();
        assert_eq!(section.total, None);
        assert_eq!(section.day_change, None);
        assert_eq!(section.day_change_percent, None);
    }

    #[test]
    fn an_incomplete_day_hides_only_a_change_that_covers_it() {
        let day = day(Some(d("12.5")), Some(d("0.01")), true);
        let on = |on: &str| [valuation(on, d("100"), ValuationStatus::PartialUnpriced)];
        let current = current(d("1250.50"), 2);
        let yesterday = investments(&current, Some(&day), &on("2026-11-10")).unwrap();
        assert_eq!(yesterday.total, Some(1250.5));
        assert_eq!(yesterday.day_change, None);
        let earlier = investments(&current, Some(&day), &on("2026-11-02")).unwrap();
        assert_eq!(earlier.day_change, Some(12.5));
    }

    #[test]
    fn the_percent_follows_the_chosen_return_method() {
        let mut result = day(None, None, true);
        result.returns.twr.period = Some(d("0.01"));
        result.returns.money_weighted.period = Some(d("0.02"));
        assert_eq!(presented_return(&result, "twr"), Some(d("0.01")));
        assert_eq!(presented_return(&result, "irr"), Some(d("0.02")));
        result.returns.money_weighted.period = None;
        assert_eq!(presented_return(&result, "irr"), Some(d("0.01")));
        result.returns.return_on_cost.period = Some(d("0.03"));
        assert_eq!(presented_return(&result, "irr"), Some(d("0.03")));
    }

    #[test]
    fn investments_carry_the_dashboard_total_and_complete_day_change() {
        let section = investments(
            &current(d("1250.50"), 2),
            Some(&day(Some(d("12.5")), Some(d("0.01")), true)),
            &[],
        )
        .unwrap();
        assert_eq!(section.total, Some(1250.5));
        assert_eq!(section.day_change, Some(12.5));
        assert_eq!(section.day_change_percent, Some(0.01));
    }

    #[test]
    fn investments_drop_an_incomplete_day_change() {
        let section = investments(
            &current(d("10"), 1),
            Some(&day(Some(d("1")), None, false)),
            &[],
        )
        .unwrap();
        assert_eq!(section.day_change, None);
        assert_eq!(section.day_change_percent, None);
    }

    #[test]
    fn investments_leave_unvalued_days_off_the_line() {
        let history = [
            valuation("2026-11-09", d("100"), ValuationStatus::Complete),
            valuation("2026-11-10", d("0"), ValuationStatus::Unavailable),
            valuation("2026-11-11", d("105"), ValuationStatus::Complete),
        ];
        let section = investments(&current(d("105"), 1), None, &history).unwrap();
        let dates: Vec<String> = section.history.iter().map(|p| p.date.to_string()).collect();
        assert_eq!(dates, ["2026-11-09", "2026-11-11"]);
    }

    #[test]
    fn net_worth_change_runs_first_to_last_point() {
        let section = net_worth_from_parts(
            Some(d("1200")),
            true,
            vec![point("2026-10-13", 1000.0), point("2026-11-11", 1200.0)],
        )
        .unwrap();
        assert_eq!(section.total, Some(1200.0));
        assert_eq!(section.change, Some(200.0));
        assert_eq!(section.change_percent, Some(0.2));
    }

    #[test]
    fn net_worth_percent_needs_a_positive_start() {
        let section = net_worth_from_parts(
            Some(d("50")),
            true,
            vec![point("2026-10-13", -100.0), point("2026-11-11", 50.0)],
        )
        .unwrap();
        assert_eq!(section.change, Some(150.0));
        assert_eq!(section.change_percent, None);
    }

    #[test]
    fn net_worth_leaves_out_a_percent_the_page_shows_as_a_multiple() {
        let section = net_worth_from_parts(
            Some(d("60000")),
            true,
            vec![point("2026-10-13", 500.0), point("2026-11-11", 60000.0)],
        )
        .unwrap();
        assert_eq!(section.change, Some(59500.0));
        assert_eq!(section.change_percent, None);
    }

    #[test]
    fn net_worth_is_absent_when_nothing_is_tracked() {
        assert_eq!(
            net_worth_from_parts(Some(Decimal::ZERO), false, Vec::new()),
            None
        );
        let flat = vec![point("2026-10-13", 0.0), point("2026-11-11", 0.0)];
        assert_eq!(net_worth_from_parts(Some(Decimal::ZERO), false, flat), None);
    }

    #[test]
    fn a_profile_emptied_this_month_shows_zero_and_the_drop() {
        let section = net_worth_from_parts(
            Some(Decimal::ZERO),
            false,
            vec![point("2026-10-13", 1000.0), point("2026-11-11", 0.0)],
        )
        .unwrap();
        assert_eq!(section.total, Some(0.0));
        assert_eq!(section.change, Some(-1000.0));
        assert_eq!(section.change_percent, Some(-1.0));
    }

    #[test]
    fn spending_fills_the_month_and_leaves_future_days_empty() {
        let by_day = [
            DayBucket {
                date: "2026-11-02".into(),
                income: 0.0,
                outflow: 40.0,
            },
            DayBucket {
                date: "2026-11-11".into(),
                income: 500.0,
                outflow: 12.5,
            },
        ];
        let section = spending_from_parts(52.5, &by_day, date("2026-11-11"));
        assert_eq!(section.spent, 52.5);
        assert_eq!(section.days.len(), 30);
        assert_eq!(section.days[0].amount, Some(0.0));
        assert!(section.days[0].amount.unwrap().is_sign_positive());
        assert_eq!(section.days[1].amount, Some(40.0));
        assert_eq!(section.days[10].amount, Some(12.5));
        assert_eq!(section.days[11].amount, None);
        assert_eq!(section.days[29].date, date("2026-11-30"));
    }

    #[test]
    fn serializes_the_fields_the_widget_reads() {
        let snapshot = WidgetSnapshot {
            version: SNAPSHOT_VERSION,
            currency: "CAD".into(),
            gain_colors: "green-up".into(),
            as_of: calculated_at(),
            investments: investments(&current(d("5"), 1), None, &[]),
            net_worth: None,
            spending: Some(spending_from_parts(0.0, &[], date("2026-02-01"))),
            top_holdings: vec![TopHolding {
                symbol: "AAPL".into(),
                name: Some("Apple Inc.".into()),
                day_change_percent: Some(0.0043),
                logo: None,
            }],
        };
        let json = serde_json::to_value(&snapshot).unwrap();
        for key in [
            "version",
            "currency",
            "gainColors",
            "asOf",
            "investments",
            "netWorth",
            "spending",
            "topHoldings",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        for key in ["symbol", "name", "dayChangePercent", "logo"] {
            assert!(json["topHoldings"][0].get(key).is_some(), "missing {key}");
        }
        for key in ["total", "dayChange", "dayChangePercent", "history"] {
            assert!(json["investments"].get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["spending"]["days"].as_array().unwrap().len(), 28);
    }

    #[test]
    fn unchanged_numbers_publish_again_only_in_a_later_hour() {
        let at = |time: &str| WidgetSnapshot {
            version: SNAPSHOT_VERSION,
            currency: "CAD".into(),
            gain_colors: "green-up".into(),
            as_of: time.parse().unwrap(),
            investments: None,
            net_worth: None,
            spending: None,
            top_holdings: Vec::new(),
        };
        let key = |time| publish_key(&at(time)).unwrap();
        assert_eq!(key("2026-12-25T21:05:00Z"), key("2026-12-25T21:55:00Z"));
        // Opened the next morning, with prices unchanged overnight.
        assert_ne!(key("2026-12-25T21:05:00Z"), key("2026-12-26T08:00:00Z"));
        let mut changed = at("2026-12-25T21:55:00Z");
        changed.currency = "USD".into();
        assert_ne!(key("2026-12-25T21:05:00Z"), publish_key(&changed).unwrap());
    }

    /// The cases of `resolveTickerLogoFilenames` in
    /// `apps/frontend/src/addons/iframe/ticker-logo-asset-bridge.test.ts`.
    #[test]
    fn logo_filenames_match_the_frontend_rules() {
        let names = ticker_logo_filenames;
        assert_eq!(names("SHOP-XTSE", None, false), ["SHOP-XTSE", "SHOP"]);
        assert_eq!(names("SHOP", Some("XTSE"), false), ["SHOP-XTSE", "SHOP"]);
        assert_eq!(
            names("SHOP.TO", None, false),
            ["SHOP-TO", "SHOP-XTSE", "SHOP"]
        );
        assert_eq!(
            names("HEIA.AS", None, false),
            ["HEIA-AS", "HEIA-XAMS", "HEIA"]
        );
        assert_eq!(names("BRK.B", None, false), ["BRK-B"]);
        assert_eq!(names("BRK.B", Some("XNYS"), false), ["BRK-B-XNYS", "BRK-B"]);
        assert_eq!(names("BTC", None, true), ["crypto/BTC"]);
        assert_eq!(
            names("BTC-USD", None, true),
            ["crypto/BTC-USD", "crypto/BTC"]
        );
        assert_eq!(names("aapl", None, false), ["AAPL"]);
        assert!(names("../etc", None, false).is_empty());
        assert!(names("A B", None, false).is_empty());
    }

    #[test]
    fn holding_labels_follow_the_dashboard() {
        assert_eq!(holding_label("SHOP.TO"), "SHOP");
        assert_eq!(holding_label("AAPL"), "AAPL");
        assert_eq!(holding_label("AAPL250321C00150000"), "AAPL");
    }

    /// The App Store expects the iOS widget to carry its app's version, which
    /// release bumps would otherwise miss. (The macOS build reads it.)
    #[test]
    fn the_ios_widget_version_follows_the_app() {
        let plist = include_str!("../widgets/ios/Info.plist");
        let version = concat!("<string>", env!("CARGO_PKG_VERSION"), "</string>");
        assert!(plist.contains(version), "set the widget to {version}");
    }

    #[test]
    fn an_unchanged_snapshot_is_not_published_twice() {
        let json = "{\"version\":2,\"test\":\"unchanged\"}";
        assert!(mark_published(json));
        assert!(!mark_published(json));
        assert!(mark_published(""));
    }
}
