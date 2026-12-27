//! The sales in a scope and period, from the recorded lot disposals: each
//! disposing activity's slices added up, in the base currency.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::Serialize;

use super::holdings_accounting::{realizes, recorded};
use super::{HoldingsRead, IncompleteHoldingsAccount};
use crate::accounts::TrackingMode;
use crate::activities::{
    Activity, NewActivity, ACTIVITY_SUBTYPE_OPTION_ASSIGNMENT, ACTIVITY_SUBTYPE_OPTION_EXERCISE,
    ACTIVITY_SUBTYPE_OPTION_EXPIRY, ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL,
};
use crate::lots::LotDisposal;
use crate::portfolio::projection::ActivityIssueKind;
use crate::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};

/// What realized the gain: a sale, or one of the other activities that close lots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RealizedSaleKind {
    Sell,
    /// A purchase that covers a short position.
    Buy,
    /// A transfer in that covers a short position.
    TransferIn,
    OptionExpiry,
    /// A return of capital beyond the remaining cost.
    ReturnOfCapital,
}

/// One activity's realized gain, added up over the lots it closed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealizedSale {
    pub activity_id: String,
    pub account_id: String,
    pub asset_id: String,
    pub symbol: Option<String>,
    pub asset_name: Option<String>,
    pub kind: RealizedSaleKind,
    pub date: NaiveDate,
    /// Units the lots gave up, whatever their side.
    pub quantity: Decimal,
    /// In the base currency; absent when a slice has no recorded base amount.
    pub cost_basis: Option<Decimal>,
    pub proceeds: Option<Decimal>,
    pub realized_gain: Option<Decimal>,
    /// The account's cost basis method when the lots were matched.
    pub cost_basis_method: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealizedSales {
    pub currency: String,
    /// Newest first.
    pub sales: Vec<RealizedSale>,
    /// Accounts tracked by holdings: they record no sales.
    pub holdings_account_count: usize,
    /// Accounts whose sales may be missing or out of date, as Holdings reports them.
    pub incomplete_accounts: Vec<IncompleteHoldingsAccount>,
}

fn decimal(text: &str) -> Option<Decimal> {
    text.parse().ok()
}

fn sum(total: Option<Decimal>, amount: Option<Decimal>) -> Option<Decimal> {
    Some(total? + amount?)
}

fn kind(activity: &Activity) -> RealizedSaleKind {
    let subtype = NewActivity::canonicalize_subtype(activity.subtype.as_deref());
    match (activity.effective_type(), subtype.as_deref()) {
        ("BUY", _) => RealizedSaleKind::Buy,
        ("TRANSFER_IN", _) => RealizedSaleKind::TransferIn,
        // Brokers put the exercise on the shares' own trade too: that is a sale.
        (
            "ADJUSTMENT",
            Some(
                ACTIVITY_SUBTYPE_OPTION_EXPIRY
                | ACTIVITY_SUBTYPE_OPTION_EXERCISE
                | ACTIVITY_SUBTYPE_OPTION_ASSIGNMENT,
            ),
        ) => RealizedSaleKind::OptionExpiry,
        (_, Some(ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL)) => RealizedSaleKind::ReturnOfCapital,
        _ => RealizedSaleKind::Sell,
    }
}

/// A slice's amounts in `base`, chosen as the Holdings page chooses them: the
/// local amount when the asset trades in the base currency, otherwise the
/// recorded base amount when it is known.
fn slice_amounts(
    disposal: &LotDisposal,
    base: &str,
) -> (Option<Decimal>, Option<Decimal>, Option<Decimal>) {
    let proceeds_known = disposal.proceeds_base_known == Some(true);
    let cost_known = disposal.cost_basis_base_known == Some(true);
    let select = |local: &str, base_amount: &str, known: bool| {
        recorded(decimal(local), &disposal.currency, base).or_else(|| {
            known
                .then(|| decimal(base_amount))
                .flatten()
                .and_then(|amount| recorded(Some(amount), &disposal.base_currency, base))
        })
    };
    (
        select(&disposal.cost_basis, &disposal.cost_basis_base, cost_known),
        select(&disposal.proceeds, &disposal.proceeds_base, proceeds_known),
        select(
            &disposal.realized_pnl,
            &disposal.realized_pnl_base,
            proceeds_known && cost_known,
        ),
    )
}

/// The sales of `account_ids` after `start` (when given) up to and including
/// `end`, the convention performance periods use for flows. Only disposals of
/// posted activities that realize a gain and were not rejected count, as on
/// the Holdings page.
pub fn realized_sales(
    read: &HoldingsRead,
    account_ids: &[String],
    start: Option<NaiveDate>,
    end: NaiveDate,
    base: &str,
) -> RealizedSales {
    let accounts: HashSet<&str> = account_ids.iter().map(String::as_str).collect();
    // As on Holdings, an unavailable account, or one whose first calculation
    // is due, shows nothing: its stored sales may be left from before a
    // calculation failed, or predate base-currency provenance.
    let available: HashSet<&str> = accounts
        .iter()
        .copied()
        .filter(|id| {
            read.unavailable_reason(id).is_none() && !read.accounting_unready(id, read.day)
        })
        .collect();
    let timezone = parse_user_timezone_or_default(&read.timezone);
    let rejected: HashSet<&str> = read
        .issues
        .iter()
        .filter(|issue| issue.kind == ActivityIssueKind::Rejected)
        .map(|issue| issue.activity_id.as_str())
        .collect();
    let activities: HashMap<&str, &Activity> = read
        .activities
        .iter()
        .filter(|activity| {
            available.contains(activity.account_id.as_str())
                && realizes(activity)
                && !rejected.contains(activity.id.as_str())
                && activity_date_in_tz(activity.activity_date, timezone) <= read.day
        })
        .map(|activity| (activity.id.as_str(), activity))
        .collect();

    let mut sales: Vec<RealizedSale> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for disposal in &read.disposals {
        let Some(activity) = activities.get(disposal.disposal_activity_id.as_str()) else {
            continue;
        };
        if disposal.account_id != activity.account_id {
            continue;
        }
        let Ok(date) = NaiveDate::parse_from_str(&disposal.disposal_date, "%Y-%m-%d") else {
            continue;
        };
        if start.is_some_and(|start| date <= start) || date > end {
            continue;
        }
        let (cost_basis, proceeds, realized_gain) = slice_amounts(disposal, base);
        let signed_quantity = decimal(&disposal.quantity).unwrap_or_default();
        // A short lot stores what its sale brought in as a negative cost, and
        // what covering it cost as negative proceeds: shown the other way
        // round, as received and paid, with the same gain.
        let (cost_basis, proceeds) = if signed_quantity.is_sign_negative() {
            (
                proceeds.map(|amount| -amount),
                cost_basis.map(|amount| -amount),
            )
        } else {
            (cost_basis, proceeds)
        };
        let quantity = signed_quantity.abs();
        if let Some(&position) = index.get(disposal.disposal_activity_id.as_str()) {
            let sale = &mut sales[position];
            sale.quantity += quantity;
            sale.cost_basis = sum(sale.cost_basis, cost_basis);
            sale.proceeds = sum(sale.proceeds, proceeds);
            sale.realized_gain = sum(sale.realized_gain, realized_gain);
            continue;
        }
        let asset = read.assets.get(&disposal.asset_id);
        index.insert(disposal.disposal_activity_id.as_str(), sales.len());
        sales.push(RealizedSale {
            activity_id: disposal.disposal_activity_id.clone(),
            account_id: disposal.account_id.clone(),
            asset_id: disposal.asset_id.clone(),
            symbol: asset.and_then(|asset| {
                asset
                    .display_code
                    .clone()
                    .or_else(|| asset.instrument_symbol.clone())
            }),
            asset_name: asset.and_then(|asset| asset.name.clone()),
            kind: kind(activity),
            date,
            quantity,
            cost_basis,
            proceeds,
            realized_gain,
            cost_basis_method: disposal.cost_basis_method.clone(),
        });
    }
    sales.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| a.activity_id.cmp(&b.activity_id))
    });

    let holdings_account_count = read
        .accounts
        .iter()
        .filter(|account| {
            accounts.contains(account.id.as_str())
                && account.tracking_mode == TrackingMode::Holdings
        })
        .count();
    // As on the Holdings page: an account whose calculation is due, running
    // or failed may be missing sales, or show ones it no longer has.
    let incomplete_accounts = account_ids
        .iter()
        .filter_map(|id| match read.unavailable_reason(id) {
            Some(reason_code) => Some(IncompleteHoldingsAccount {
                account_id: id.clone(),
                status: "unavailable",
                reason_code,
            }),
            None => read.pending_account(id, read.day),
        })
        .collect();
    RealizedSales {
        currency: base.to_string(),
        sales,
        holdings_account_count,
        incomplete_accounts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Account;
    use crate::activities::ActivityStatus;
    use crate::assets::Asset;
    use crate::portfolio::holdings::CALCULATION_REQUIRED;
    use crate::portfolio::projection::ActivityIssue;
    use rust_decimal_macros::dec;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("test date")
    }

    fn activity(id: &str, account: &str, kind: &str, date: &str) -> Activity {
        let now = chrono::Utc::now();
        Activity {
            id: id.to_string(),
            account_id: account.to_string(),
            asset_id: Some("NVDA".to_string()),
            activity_type: kind.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: day(date).and_hms_opt(12, 0, 0).expect("noon").and_utc(),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: None,
            fee: None,
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            description: None,
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn slice(
        activity: &str,
        lot: &str,
        date: &str,
        cost: Decimal,
        proceeds: Decimal,
    ) -> LotDisposal {
        LotDisposal {
            id: format!("{activity}-{lot}"),
            lot_id: lot.to_string(),
            account_id: "broker".to_string(),
            asset_id: "NVDA".to_string(),
            disposal_activity_id: activity.to_string(),
            disposal_date: date.to_string(),
            quantity: "10".to_string(),
            proceeds: proceeds.to_string(),
            cost_basis: cost.to_string(),
            realized_pnl: (proceeds - cost).to_string(),
            proceeds_base: proceeds.to_string(),
            cost_basis_base: cost.to_string(),
            realized_pnl_base: (proceeds - cost).to_string(),
            proceeds_base_known: Some(true),
            cost_basis_base_known: Some(true),
            currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: "1".to_string(),
            cost_basis_method: "FIFO".to_string(),
            created_at: String::new(),
        }
    }

    fn read(activities: Vec<Activity>, disposals: Vec<LotDisposal>) -> HoldingsRead {
        HoldingsRead {
            day: day("2026-12-31"),
            timezone: "UTC".to_string(),
            base_currency: "USD".to_string(),
            accounts: vec![Account {
                id: "broker".to_string(),
                tracking_mode: TrackingMode::Transactions,
                ..Default::default()
            }],
            assets: HashMap::from([(
                "NVDA".to_string(),
                Asset {
                    id: "NVDA".to_string(),
                    display_code: Some("NVDA".to_string()),
                    name: Some("NVIDIA".to_string()),
                    ..Default::default()
                },
            )]),
            activities,
            disposals,
            // A calculated account, as one with stored sales is.
            last_valued: HashMap::from([("broker".to_string(), day("2026-12-31"))]),
            ..Default::default()
        }
    }

    fn accounts() -> Vec<String> {
        vec!["broker".to_string()]
    }

    #[test]
    fn a_sale_adds_up_the_lots_it_closed() {
        let read = read(
            vec![activity("sell-1", "broker", "SELL", "2026-03-14")],
            vec![
                slice("sell-1", "lot-a", "2026-03-14", dec!(1000), dec!(1995)),
                slice("sell-1", "lot-b", "2026-03-14", dec!(1500), dec!(1995)),
            ],
        );

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        assert_eq!(result.sales.len(), 1);
        let sale = &result.sales[0];
        assert_eq!(sale.kind, RealizedSaleKind::Sell);
        assert_eq!(sale.symbol.as_deref(), Some("NVDA"));
        assert_eq!(sale.quantity, dec!(20));
        assert_eq!(sale.cost_basis, Some(dec!(2500)));
        assert_eq!(sale.proceeds, Some(dec!(3990)));
        assert_eq!(sale.realized_gain, Some(dec!(1490)));
        assert_eq!(sale.cost_basis_method, "FIFO");
    }

    #[test]
    fn the_period_starts_after_its_first_day_and_includes_its_last() {
        let read = read(
            vec![
                activity("on-start", "broker", "SELL", "2026-01-01"),
                activity("inside", "broker", "SELL", "2026-06-01"),
                activity("on-end", "broker", "SELL", "2026-12-01"),
                activity("after", "broker", "SELL", "2026-12-02"),
            ],
            vec![
                slice("on-start", "lot-a", "2026-01-01", dec!(100), dec!(110)),
                slice("inside", "lot-b", "2026-06-01", dec!(100), dec!(120)),
                slice("on-end", "lot-c", "2026-12-01", dec!(100), dec!(130)),
                slice("after", "lot-d", "2026-12-02", dec!(100), dec!(140)),
            ],
        );

        let result = realized_sales(
            &read,
            &accounts(),
            Some(day("2026-01-01")),
            day("2026-12-01"),
            "USD",
        );

        let ids: Vec<&str> = result
            .sales
            .iter()
            .map(|s| s.activity_id.as_str())
            .collect();
        assert_eq!(ids, vec!["on-end", "inside"]);
    }

    #[test]
    fn shares_sold_through_an_assignment_are_a_sale() {
        // Brokers put the same subtype on the contract and on the shares.
        let with_subtype = |id: &str, kind: &str| {
            let mut row = activity(id, "broker", kind, "2026-03-01");
            row.subtype = Some(ACTIVITY_SUBTYPE_OPTION_ASSIGNMENT.to_string());
            row
        };
        let read = read(
            vec![
                with_subtype("contract", "ADJUSTMENT"),
                with_subtype("shares", "SELL"),
            ],
            vec![
                slice("contract", "lot-a", "2026-03-01", dec!(0), dec!(300)),
                slice("shares", "lot-b", "2026-03-01", dec!(100), dec!(150)),
            ],
        );

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        let kind = |id: &str| {
            result
                .sales
                .iter()
                .find(|sale| sale.activity_id == id)
                .map(|sale| sale.kind)
        };
        assert_eq!(kind("contract"), Some(RealizedSaleKind::OptionExpiry));
        assert_eq!(kind("shares"), Some(RealizedSaleKind::Sell));
    }

    #[test]
    fn rejected_and_non_realizing_activities_are_left_out_as_on_holdings() {
        let mut read = read(
            vec![
                activity("rejected", "broker", "SELL", "2026-03-01"),
                activity("transfer-out", "broker", "TRANSFER_OUT", "2026-04-01"),
                activity("kept", "broker", "SELL", "2026-05-01"),
            ],
            vec![
                slice("rejected", "lot-a", "2026-03-01", dec!(100), dec!(150)),
                slice("transfer-out", "lot-b", "2026-04-01", dec!(100), dec!(100)),
                slice("kept", "lot-c", "2026-05-01", dec!(100), dec!(90)),
                slice(
                    "unknown-activity",
                    "lot-d",
                    "2026-05-02",
                    dec!(100),
                    dec!(200),
                ),
            ],
        );
        read.issues.push(ActivityIssue {
            activity_id: "rejected".to_string(),
            kind: ActivityIssueKind::Rejected,
            message: String::new(),
            reason: None,
        });

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        assert_eq!(result.sales.len(), 1);
        assert_eq!(result.sales[0].activity_id, "kept");
        assert_eq!(result.sales[0].realized_gain, Some(dec!(-10)));
    }

    #[test]
    fn a_slice_without_a_known_base_amount_leaves_the_sale_without_one() {
        let mut foreign = slice("sell-1", "lot-a", "2026-03-14", dec!(1000), dec!(1200));
        foreign.currency = "EUR".to_string();
        foreign.proceeds_base_known = None;
        let read = read(
            vec![activity("sell-1", "broker", "SELL", "2026-03-14")],
            vec![
                foreign,
                slice("sell-1", "lot-b", "2026-03-14", dec!(100), dec!(150)),
            ],
        );

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        let sale = &result.sales[0];
        assert_eq!(sale.cost_basis, Some(dec!(1100)));
        assert_eq!(sale.proceeds, None);
        assert_eq!(sale.realized_gain, None);
    }

    #[test]
    fn counts_the_accounts_tracked_by_holdings() {
        let mut read = read(Vec::new(), Vec::new());
        read.accounts.push(Account {
            id: "manual".to_string(),
            tracking_mode: TrackingMode::Holdings,
            ..Default::default()
        });
        let ids = vec!["broker".to_string(), "manual".to_string()];

        let result = realized_sales(&read, &ids, None, day("2026-12-31"), "USD");

        assert!(result.sales.is_empty());
        assert_eq!(result.holdings_account_count, 1);
    }

    #[test]
    fn a_short_cover_shows_what_the_short_sale_received_and_the_cover_paid() {
        // A short of 10 sold for 120 and covered for 100: the lot stores its
        // sale as a cost of -120, and the cover as proceeds of -100.
        let mut cover = slice("cover-1", "lot-a", "2026-03-14", dec!(-120), dec!(-100));
        cover.quantity = "-10".to_string();
        let read = read(
            vec![activity("cover-1", "broker", "BUY", "2026-03-14")],
            vec![cover],
        );

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        let sale = &result.sales[0];
        assert_eq!(sale.kind, RealizedSaleKind::Buy);
        assert_eq!(sale.quantity, dec!(10));
        assert_eq!(sale.cost_basis, Some(dec!(100)));
        assert_eq!(sale.proceeds, Some(dec!(120)));
        assert_eq!(sale.realized_gain, Some(dec!(20)));
    }

    #[test]
    fn reports_accounts_whose_calculation_is_due_or_failed_as_holdings_does() {
        let sold = || {
            read(
                vec![activity("sell-1", "broker", "SELL", "2026-03-14")],
                vec![slice("sell-1", "lot-a", "2026-03-14", dec!(100), dec!(150))],
            )
        };
        let reasons = |read: &HoldingsRead| {
            realized_sales(read, &accounts(), None, day("2026-12-31"), "USD")
                .incomplete_accounts
                .into_iter()
                .map(|account| (account.status, account.reason_code))
                .collect::<Vec<_>>()
        };

        // Never valued: its first calculation is still due.
        let mut unvalued = sold();
        unvalued.last_valued.clear();
        assert_eq!(reasons(&unvalued), vec![("pending", CALCULATION_REQUIRED)]);

        let mut valued = sold();
        assert!(reasons(&valued).is_empty());

        valued.failed_accounts.insert("broker".to_string());
        assert_eq!(reasons(&valued), vec![("unavailable", "PROJECTION_FAILED")]);
    }

    #[test]
    fn an_account_awaiting_its_first_calculation_shows_no_sales_as_on_holdings() {
        let mut read = read(
            vec![activity("sell-1", "broker", "SELL", "2026-03-14")],
            vec![slice("sell-1", "lot-a", "2026-03-14", dec!(100), dec!(150))],
        );
        read.last_valued.clear();

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        assert!(result.sales.is_empty());
        assert_eq!(
            result
                .incomplete_accounts
                .iter()
                .map(|account| (account.status, account.reason_code))
                .collect::<Vec<_>>(),
            vec![("pending", CALCULATION_REQUIRED)]
        );
    }

    #[test]
    fn an_unavailable_account_shows_no_sales_as_on_holdings() {
        let mut read = read(
            vec![activity("sell-1", "broker", "SELL", "2026-03-14")],
            vec![slice("sell-1", "lot-a", "2026-03-14", dec!(100), dec!(150))],
        );
        read.failed_accounts.insert("broker".to_string());

        let result = realized_sales(&read, &accounts(), None, day("2026-12-31"), "USD");

        assert!(result.sales.is_empty());
        assert_eq!(result.incomplete_accounts.len(), 1);
    }
}
