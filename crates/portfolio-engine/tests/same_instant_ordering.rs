//! Regression tests for same-timestamp activity ordering (date-only broker feeds
//! and CSV imports where multiple trades on the same day share an identical
//! timestamp and `created_at` reflects arbitrary batch insertion order).

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use wealthfolio_portfolio_engine::model::*;
use wealthfolio_portfolio_engine::Engine;

const TRADE_DAY_TS: &str = "2026-11-25T05:00:00Z"; // 2026-11-25 midnight America/New_York

fn ts(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("valid RFC3339 timestamp")
        .with_timezone(&Utc)
}

fn equity_trade(
    id: &str,
    kind: &str,
    subtype: Option<&str>,
    created_at: &str,
    quantity: Decimal,
    unit_price: Decimal,
    amount: Decimal,
) -> RawActivity {
    RawActivity {
        id: id.into(),
        account_id: "schwab-1".into(),
        asset_id: Some("QQQ".into()),
        activity_type: kind.into(),
        activity_type_override: None,
        subtype: subtype.map(str::to_string),
        status: "POSTED".into(),
        timestamp: ts(TRADE_DAY_TS),
        quantity: Some(quantity),
        unit_price: Some(unit_price),
        amount: Some(amount),
        fee: Some(dec!(0)),
        tax: Some(dec!(0)),
        currency: "USD".into(),
        fx_rate: None,
        source_group_id: None,
        external_transfer: None,
        source_system: Some("SNAPTRADE".into()),
        is_user_modified: false,
        created_at: ts(created_at),
        updated_at: ts(created_at),
    }
}

fn schwab_facts(activities: Vec<RawActivity>, as_of: NaiveDate) -> RawFacts {
    RawFacts {
        policy: Policy::new(
            Currency::parse("USD").expect("valid USD currency"),
            chrono_tz::America::New_York,
            as_of,
        ),
        accounts: vec![RawAccount {
            id: "schwab-1".into(),
            currency: "USD".into(),
            account_type: "SECURITIES".into(),
            tracking_mode: "TRANSACTIONS".into(),
            is_archived: false,
            cost_basis_method: Some("FIFO".into()),
        }],
        assets: vec![RawAsset {
            id: "QQQ".into(),
            quote_currency: "USD".into(),
            kind: "INVESTMENT".into(),
            instrument_type: Some("EQUITY".into()),
            contract_multiplier: None,
            alternative: false,
            option_expiration: None,
        }],
        activities,
        quotes: vec![],
        fx_rates: vec![],
        observed_snapshots: vec![],
    }
}

/// Reproduces a real Schwab same-day roundtrip where SnapTrade returns all
/// trades at the same date-only timestamp and the SELL arrives (with an earlier
/// `created_at` and lower UUID) before one or both BUY legs. Without
/// same-instant type precedence, the SELL hits a shortfall/missing position and
/// the subsequent BUY leaves phantom shares.
#[test]
fn same_instant_roundtrip_cancels_cleanly_even_when_sell_inserted_before_buy() {
    let sell = equity_trade(
        "1000-sell",
        "SELL",
        None,
        "2026-11-27T23:05:19.001Z",
        dec!(550.7059),
        dec!(632.1306),
        dec!(348110.86),
    );
    let buy_1 = equity_trade(
        "2000-buy-1",
        "BUY",
        None,
        "2026-11-27T23:05:19.002Z",
        dec!(275.0340),
        dec!(623.9674),
        dec!(171612.26),
    );
    let buy_2 = equity_trade(
        "3000-buy-2",
        "BUY",
        None,
        "2026-11-27T23:05:19.003Z",
        dec!(275.6719),
        dec!(623.9300),
        dec!(171999.97),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(vec![sell, buy_1, buy_2], as_of)).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no shortfall/rejection diagnostics, got: {:?}",
        bundle.diagnostics
    );

    let account = &bundle.final_state.accounts[&AccountId::new("schwab-1")];
    let qqq_qty = account
        .positions
        .get(&AssetId::new("QQQ"))
        .map(|p| p.quantity)
        .unwrap_or(Decimal::ZERO);
    assert_eq!(qqq_qty, Decimal::ZERO, "roundtrip must cancel to 0 shares");

    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    // Proceeds 348,110.86 - (171,612.26 + 171,999.97) = 4,498.63
    assert_eq!(realized, dec!(4498.63));
}

#[test]
fn same_instant_short_sell_and_cover_cancel_without_rejection() {
    // Cover inserted before short open, with lower id and earlier created_at.
    let cover = equity_trade(
        "1000-cover",
        "BUY",
        Some("BUY_TO_CLOSE"),
        "2026-11-27T23:05:19.001Z",
        dec!(10),
        dec!(95),
        dec!(950),
    );
    let short_open = equity_trade(
        "2000-short",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-27T23:05:19.002Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(vec![cover, short_open], as_of)).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no rejection diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let account = &bundle.final_state.accounts[&AccountId::new("schwab-1")];
    let qqq_qty = account
        .positions
        .get(&AssetId::new("QQQ"))
        .map(|p| p.quantity)
        .unwrap_or(Decimal::ZERO);
    assert_eq!(qqq_qty, Decimal::ZERO);
}

#[test]
fn same_instant_dividend_return_of_capital_after_buy_reduces_basis_without_rejection() {
    let mut roc = equity_trade(
        "1000-roc",
        "DIVIDEND",
        Some("RETURN_OF_CAPITAL"),
        "2026-11-27T23:05:19.001Z",
        dec!(0),
        dec!(0),
        dec!(50),
    );
    roc.quantity = None;
    roc.unit_price = None;
    let buy = equity_trade(
        "2000-buy",
        "BUY",
        None,
        "2026-11-27T23:05:19.002Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(vec![roc, buy], as_of)).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no rejection diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let pos =
        &bundle.final_state.accounts[&AccountId::new("schwab-1")].positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(10));
    assert_eq!(pos.total_cost_basis, dec!(950));
}

#[test]
fn same_instant_split_scales_prior_lot_before_same_day_sell_and_leaves_same_day_buy_unscaled() {
    // Prior-day lot: 10 shares @ 100 = 1000 basis.
    let mut prior_buy = equity_trade(
        "0001-prior-buy",
        "BUY",
        None,
        "2026-11-24T23:05:19.000Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );
    prior_buy.timestamp = ts("2026-11-24T05:00:00Z");

    // Same day (2026-11-25): 2-for-1 split scales prior 10 -> 20 shares @ 50,
    // same-day BUY adds 5 post-split shares @ 52 (unscaled),
    // same-day SELL sells 20 shares @ 55 (relieves split-adjusted 20 @ 50 => +100 PnL).
    // Inserted in worst order: SELL first, BUY second, SPLIT last.
    let sell = equity_trade(
        "1000-sell",
        "SELL",
        None,
        "2026-11-27T23:05:19.001Z",
        dec!(20),
        dec!(55),
        dec!(1100),
    );
    let buy = equity_trade(
        "2000-buy",
        "BUY",
        None,
        "2026-11-27T23:05:19.002Z",
        dec!(5),
        dec!(52),
        dec!(260),
    );
    let mut split = equity_trade(
        "3000-split",
        "SPLIT",
        None,
        "2026-11-27T23:05:19.003Z",
        dec!(2),
        dec!(0),
        dec!(0),
    );
    split.unit_price = None;
    split.amount = None;

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine =
        Engine::new(schwab_facts(vec![prior_buy, sell, buy, split], as_of)).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let pos =
        &bundle.final_state.accounts[&AccountId::new("schwab-1")].positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(5));
    assert_eq!(pos.total_cost_basis, dec!(260));
    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    assert_eq!(realized, dec!(100));
}

#[test]
fn same_instant_bidirectional_security_transfers_preserve_basis_and_leave_empty_cache() {
    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let prior_ts = "2026-11-20T05:00:00Z";
    let transfer_ts = TRADE_DAY_TS;

    let make_activity =
        |id: &str, account: &str, asset: &str, kind: &str, timestamp: &str, group: Option<&str>| {
            RawActivity {
                id: id.into(),
                account_id: account.into(),
                asset_id: Some(asset.into()),
                activity_type: kind.into(),
                activity_type_override: None,
                subtype: None,
                status: "POSTED".into(),
                timestamp: ts(timestamp),
                quantity: Some(dec!(10)),
                unit_price: Some(dec!(0)),
                amount: Some(dec!(0)),
                fee: Some(dec!(0)),
                tax: Some(dec!(0)),
                currency: "USD".into(),
                fx_rate: None,
                source_group_id: group.map(str::to_string),
                external_transfer: Some(false),
                source_system: None,
                is_user_modified: false,
                created_at: ts(timestamp),
                updated_at: ts(timestamp),
            }
        };

    let mut buy_aapl = make_activity("buy-aapl", "acc-a", "AAPL", "BUY", prior_ts, None);
    buy_aapl.unit_price = Some(dec!(150));
    buy_aapl.amount = Some(dec!(1500));

    let mut buy_msft = make_activity("buy-msft", "acc-b", "MSFT", "BUY", prior_ts, None);
    buy_msft.unit_price = Some(dec!(300));
    buy_msft.amount = Some(dec!(3000));

    // Bidirectional same-timestamp transfers: A -> B (AAPL) and B -> A (MSFT).
    let aapl_out = make_activity(
        "t-aapl-out",
        "acc-a",
        "AAPL",
        "TRANSFER_OUT",
        transfer_ts,
        Some("grp-aapl"),
    );
    let aapl_in = make_activity(
        "t-aapl-in",
        "acc-b",
        "AAPL",
        "TRANSFER_IN",
        transfer_ts,
        Some("grp-aapl"),
    );
    let msft_out = make_activity(
        "t-msft-out",
        "acc-b",
        "MSFT",
        "TRANSFER_OUT",
        transfer_ts,
        Some("grp-msft"),
    );
    let msft_in = make_activity(
        "t-msft-in",
        "acc-a",
        "MSFT",
        "TRANSFER_IN",
        transfer_ts,
        Some("grp-msft"),
    );

    let facts = RawFacts {
        policy: Policy::new(
            Currency::parse("USD").expect("valid USD currency"),
            chrono_tz::America::New_York,
            as_of,
        ),
        accounts: vec![
            RawAccount {
                id: "acc-a".into(),
                currency: "USD".into(),
                account_type: "SECURITIES".into(),
                tracking_mode: "TRANSACTIONS".into(),
                is_archived: false,
                cost_basis_method: Some("FIFO".into()),
            },
            RawAccount {
                id: "acc-b".into(),
                currency: "USD".into(),
                account_type: "SECURITIES".into(),
                tracking_mode: "TRANSACTIONS".into(),
                is_archived: false,
                cost_basis_method: Some("FIFO".into()),
            },
        ],
        assets: vec![
            RawAsset {
                id: "AAPL".into(),
                quote_currency: "USD".into(),
                kind: "INVESTMENT".into(),
                instrument_type: Some("EQUITY".into()),
                contract_multiplier: None,
                alternative: false,
                option_expiration: None,
            },
            RawAsset {
                id: "MSFT".into(),
                quote_currency: "USD".into(),
                kind: "INVESTMENT".into(),
                instrument_type: Some("EQUITY".into()),
                contract_multiplier: None,
                alternative: false,
                option_expiration: None,
            },
        ],
        activities: vec![buy_aapl, buy_msft, aapl_out, aapl_in, msft_out, msft_in],
        quotes: vec![],
        fx_rates: vec![],
        observed_snapshots: vec![],
    };

    let engine = Engine::new(facts).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        bundle.diagnostics
    );
    assert!(
        bundle.final_state.transfer_cache.is_empty(),
        "transfer_cache must be empty after bidirectional transfers, got: {:?}",
        bundle.final_state.transfer_cache
    );

    let acc_a = &bundle.final_state.accounts[&AccountId::new("acc-a")];
    let acc_b = &bundle.final_state.accounts[&AccountId::new("acc-b")];
    assert_eq!(acc_a.positions[&AssetId::new("MSFT")].quantity, dec!(10));
    assert_eq!(
        acc_a.positions[&AssetId::new("MSFT")].total_cost_basis,
        dec!(3000)
    );
    assert_eq!(acc_b.positions[&AssetId::new("AAPL")].quantity, dec!(10));
    assert_eq!(
        acc_b.positions[&AssetId::new("AAPL")].total_cost_basis,
        dec!(1500)
    );
}

#[test]
fn same_instant_long_to_short_reversal_preserves_close_before_open() {
    // Existing long position: +10 QQQ @ 100.
    let mut prior_buy = equity_trade(
        "0001-prior-long",
        "BUY",
        None,
        "2026-11-24T23:05:19.000Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );
    prior_buy.timestamp = ts("2026-11-24T05:00:00Z");

    // Same-timestamp reversal: close the +10 long @ 110, then open -10 short @ 112.
    let close_long = equity_trade(
        "1000-stc",
        "SELL",
        Some("SELL_TO_CLOSE"),
        "2026-11-25T15:00:00.001Z",
        dec!(10),
        dec!(110),
        dec!(1100),
    );
    let open_short = equity_trade(
        "2000-sto",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-25T15:00:00.002Z",
        dec!(10),
        dec!(112),
        dec!(1120),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine =
        Engine::new(schwab_facts(vec![prior_buy, close_long, open_short], as_of)).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no reversal rejection diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let account = &bundle.final_state.accounts[&AccountId::new("schwab-1")];
    let pos = &account.positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(-10), "account must finish short 10");
    assert_eq!(pos.total_cost_basis, dec!(-1120));
    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    assert_eq!(realized, dec!(100), "closed long must realize +100");
    // Cash: -1000 (buy) + 1100 (close long) + 1120 (open short) = +1220.
    assert_eq!(
        account.cash[&Currency::parse("USD").expect("USD")],
        dec!(1220)
    );
}

#[test]
fn same_instant_short_to_long_reversal_preserves_cover_before_open() {
    // Existing short position: -10 QQQ @ 100.
    let mut prior_short = equity_trade(
        "0001-prior-short",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-24T23:05:19.000Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );
    prior_short.timestamp = ts("2026-11-24T05:00:00Z");

    // Same-timestamp reversal: cover -10 short @ 90, then open +10 long @ 92.
    let cover_short = equity_trade(
        "1000-btc",
        "BUY",
        Some("BUY_TO_CLOSE"),
        "2026-11-25T15:00:00.001Z",
        dec!(10),
        dec!(90),
        dec!(900),
    );
    let open_long = equity_trade(
        "2000-bto",
        "BUY",
        None,
        "2026-11-25T15:00:00.002Z",
        dec!(10),
        dec!(92),
        dec!(920),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(
        vec![prior_short, cover_short, open_long],
        as_of,
    ))
    .expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no reversal rejection diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let account = &bundle.final_state.accounts[&AccountId::new("schwab-1")];
    let pos = &account.positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(10), "account must finish long 10");
    assert_eq!(pos.total_cost_basis, dec!(920));
    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    assert_eq!(realized, dec!(100), "covered short must realize +100");
    // Cash: +1000 (short) - 900 (cover) - 920 (buy long) = -820.
    assert_eq!(
        account.cash[&Currency::parse("USD").expect("USD")],
        dec!(-820)
    );
}

#[test]
fn same_instant_reciprocal_same_security_transfers_preserve_basis_and_leave_empty_cache() {
    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let prior_ts = "2026-11-20T05:00:00Z";
    let transfer_ts = TRADE_DAY_TS;

    let make_activity = |id: &str,
                         account: &str,
                         kind: &str,
                         timestamp: &str,
                         qty: Decimal,
                         group: Option<&str>| {
        RawActivity {
            id: id.into(),
            account_id: account.into(),
            asset_id: Some("AAPL".into()),
            activity_type: kind.into(),
            activity_type_override: None,
            subtype: None,
            status: "POSTED".into(),
            timestamp: ts(timestamp),
            quantity: Some(qty),
            unit_price: Some(dec!(0)),
            amount: Some(dec!(0)),
            fee: Some(dec!(0)),
            tax: Some(dec!(0)),
            currency: "USD".into(),
            fx_rate: None,
            source_group_id: group.map(str::to_string),
            external_transfer: Some(false),
            source_system: None,
            is_user_modified: false,
            created_at: ts(timestamp),
            updated_at: ts(timestamp),
        }
    };

    // Account A holds 10 AAPL @ 100 (= 1000 basis); Account B holds 5 AAPL @ 200 (= 1000 basis).
    let mut buy_a = make_activity("buy-a", "acc-a", "BUY", prior_ts, dec!(10), None);
    buy_a.unit_price = Some(dec!(100));
    buy_a.amount = Some(dec!(1000));

    let mut buy_b = make_activity("buy-b", "acc-b", "BUY", prior_ts, dec!(5), None);
    buy_b.unit_price = Some(dec!(200));
    buy_b.amount = Some(dec!(1000));

    // Reciprocal same-timestamp transfers of the SAME security (AAPL):
    // A -> B (10 AAPL @ 100) and B -> A (5 AAPL @ 200).
    let a_out = make_activity(
        "t-a-out",
        "acc-a",
        "TRANSFER_OUT",
        transfer_ts,
        dec!(10),
        Some("grp-a-to-b"),
    );
    let b_in = make_activity(
        "t-b-in",
        "acc-b",
        "TRANSFER_IN",
        transfer_ts,
        dec!(10),
        Some("grp-a-to-b"),
    );
    let b_out = make_activity(
        "t-b-out",
        "acc-b",
        "TRANSFER_OUT",
        transfer_ts,
        dec!(5),
        Some("grp-b-to-a"),
    );
    let a_in = make_activity(
        "t-a-in",
        "acc-a",
        "TRANSFER_IN",
        transfer_ts,
        dec!(5),
        Some("grp-b-to-a"),
    );

    let facts = RawFacts {
        policy: Policy::new(
            Currency::parse("USD").expect("valid USD currency"),
            chrono_tz::America::New_York,
            as_of,
        ),
        accounts: vec![
            RawAccount {
                id: "acc-a".into(),
                currency: "USD".into(),
                account_type: "SECURITIES".into(),
                tracking_mode: "TRANSACTIONS".into(),
                is_archived: false,
                cost_basis_method: Some("FIFO".into()),
            },
            RawAccount {
                id: "acc-b".into(),
                currency: "USD".into(),
                account_type: "SECURITIES".into(),
                tracking_mode: "TRANSACTIONS".into(),
                is_archived: false,
                cost_basis_method: Some("FIFO".into()),
            },
        ],
        assets: vec![RawAsset {
            id: "AAPL".into(),
            quote_currency: "USD".into(),
            kind: "INVESTMENT".into(),
            instrument_type: Some("EQUITY".into()),
            contract_multiplier: None,
            alternative: false,
            option_expiration: None,
        }],
        activities: vec![buy_a, buy_b, a_out, b_in, b_out, a_in],
        quotes: vec![],
        fx_rates: vec![],
        observed_snapshots: vec![],
    };

    let engine = Engine::new(facts).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        bundle.diagnostics
    );
    assert!(
        bundle.final_state.transfer_cache.is_empty(),
        "transfer_cache must be empty after reciprocal same-security transfers, got: {:?}",
        bundle.final_state.transfer_cache
    );

    let acc_a =
        &bundle.final_state.accounts[&AccountId::new("acc-a")].positions[&AssetId::new("AAPL")];
    let acc_b =
        &bundle.final_state.accounts[&AccountId::new("acc-b")].positions[&AssetId::new("AAPL")];
    assert_eq!(acc_a.quantity, dec!(5));
    assert_eq!(acc_a.total_cost_basis, dec!(1000));
    assert_eq!(acc_b.quantity, dec!(10));
    assert_eq!(acc_b.total_cost_basis, dec!(1000));
}

#[test]
fn same_instant_reversal_preserves_notional_distribution_before_closing_sale() {
    // Existing long: 10 QQQ @ 100 (= 1000 basis).
    let mut prior_buy = equity_trade(
        "0001-prior-long",
        "BUY",
        None,
        "2026-11-24T23:05:19.000Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );
    prior_buy.timestamp = ts("2026-11-24T05:00:00Z");

    // Same timestamp: notional distribution (+50 basis -> 1050), close long @ 110
    // (realized PnL = 1100 - 1050 = +50), then open short -10 @ 112.
    let mut notional = equity_trade(
        "1000-notional",
        "ADJUSTMENT",
        Some("NOTIONAL_DISTRIBUTION"),
        "2026-11-25T15:00:00.001Z",
        dec!(0),
        dec!(0),
        dec!(50),
    );
    notional.quantity = None;
    notional.unit_price = None;

    let close_long = equity_trade(
        "2000-stc",
        "SELL",
        Some("SELL_TO_CLOSE"),
        "2026-11-25T15:00:00.002Z",
        dec!(10),
        dec!(110),
        dec!(1100),
    );
    let open_short = equity_trade(
        "3000-sto",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-25T15:00:00.003Z",
        dec!(10),
        dec!(112),
        dec!(1120),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(
        vec![prior_buy, notional, close_long, open_short],
        as_of,
    ))
    .expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no diagnostics, got: {:?}",
        bundle.diagnostics
    );
    let pos =
        &bundle.final_state.accounts[&AccountId::new("schwab-1")].positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(-10));
    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    assert_eq!(
        realized,
        dec!(50),
        "notional distribution (+50 basis) must apply before closing sale"
    );
}

#[test]
fn same_instant_drip_stays_atomic_when_buy_leg_rejects_alongside_buy_to_close() {
    // A DRIP (dividend + buy sharing one source) alongside a same-timestamp
    // BUY_TO_CLOSE must never be split across application chunks: if the buy
    // leg rejects (e.g. missing FX rate for EUR asset in USD account), the
    // dividend cash leg must also roll back cleanly.
    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let mut drip = equity_trade(
        "1000-drip",
        "DIVIDEND",
        Some("DRIP"),
        "2026-11-25T15:00:00.001Z",
        dec!(1),
        dec!(100),
        dec!(100),
    );
    drip.asset_id = Some("EUR_ETF".into());
    drip.currency = "EUR".into();

    let mut btc = equity_trade(
        "2000-btc",
        "BUY",
        Some("BUY_TO_CLOSE"),
        "2026-11-25T15:00:00.002Z",
        dec!(1),
        dec!(100),
        dec!(100),
    );
    btc.asset_id = Some("EUR_ETF".into());
    btc.currency = "EUR".into();

    let mut facts = schwab_facts(vec![drip, btc], as_of);
    // Quote in USD while the DRIP activity is denominated in EUR with no FX
    // rate so the buy leg genuinely rejects and exercises atomic rollback.
    facts.assets.push(RawAsset {
        id: "EUR_ETF".into(),
        quote_currency: "USD".into(),
        kind: "INVESTMENT".into(),
        instrument_type: Some("EQUITY".into()),
        contract_multiplier: None,
        alternative: false,
        option_expiration: None,
    });
    let engine = Engine::new(facts).expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.iter().any(|d| {
            d.code == wealthfolio_portfolio_engine::DiagnosticCode::ActivityRejected
                && d.source == "1000-drip"
        }),
        "expected DRIP buy leg to reject on missing EUR->USD FX rate, got: {:?}",
        bundle.diagnostics
    );

    let account = &bundle.final_state.accounts[&AccountId::new("schwab-1")];
    let eur_qty = account
        .positions
        .get(&AssetId::new("EUR_ETF"))
        .map(|p| p.quantity)
        .unwrap_or(Decimal::ZERO);
    assert_eq!(eur_qty, Decimal::ZERO, "rejected DRIP must not create lots");
    let eur_cash = account
        .cash
        .get(&Currency::parse("EUR").expect("EUR"))
        .copied()
        .unwrap_or(Decimal::ZERO);
    assert_eq!(
        eur_cash,
        Decimal::ZERO,
        "rejected DRIP must roll back both dividend and buy legs atomically"
    );
}

#[test]
fn same_instant_multi_fill_reversal_defers_all_openings_in_order_behind_close() {
    // Existing long: +10 QQQ @ 100.
    let mut prior_buy = equity_trade(
        "0001-prior-long",
        "BUY",
        None,
        "2026-11-24T23:05:19.000Z",
        dec!(10),
        dec!(100),
        dec!(1000),
    );
    prior_buy.timestamp = ts("2026-11-24T05:00:00Z");

    // Same-timestamp reversal with two split short-opening fills (4 @ 112, then
    // 6 @ 114), a long close (10 @ 110), and a partial cover (4 @ 108) that
    // must close the first short fill (4 @ 112 -> +16 PnL) under FIFO.
    let open_1 = equity_trade(
        "1000-sto-1",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-25T15:00:00.001Z",
        dec!(4),
        dec!(112),
        dec!(448),
    );
    let open_2 = equity_trade(
        "2000-sto-2",
        "SELL",
        Some("SELL_TO_OPEN"),
        "2026-11-25T15:00:00.002Z",
        dec!(6),
        dec!(114),
        dec!(684),
    );
    let close_long = equity_trade(
        "3000-stc",
        "SELL",
        Some("SELL_TO_CLOSE"),
        "2026-11-25T15:00:00.003Z",
        dec!(10),
        dec!(110),
        dec!(1100),
    );
    let cover_partial = equity_trade(
        "4000-btc",
        "BUY",
        Some("BUY_TO_CLOSE"),
        "2026-11-25T15:00:00.004Z",
        dec!(4),
        dec!(108),
        dec!(432),
    );

    let as_of = NaiveDate::from_ymd_opt(2026, 11, 25).expect("valid date");
    let engine = Engine::new(schwab_facts(
        vec![prior_buy, open_1, open_2, close_long, cover_partial],
        as_of,
    ))
    .expect("engine");
    let bundle = engine.project().expect("projection");

    assert!(
        bundle.diagnostics.is_empty(),
        "expected no diagnostics on multi-fill reversal, got: {:?}",
        bundle.diagnostics
    );
    let pos =
        &bundle.final_state.accounts[&AccountId::new("schwab-1")].positions[&AssetId::new("QQQ")];
    assert_eq!(pos.quantity, dec!(-6));
    // Remaining 6 short shares must come from `open_2` (6 @ 114 = -684 basis),
    // proving `open_1` (4 @ 112) remained ahead of `open_2` and was covered first.
    assert_eq!(pos.total_cost_basis, dec!(-684));
    let realized: Decimal = bundle.disposals.iter().map(|d| d.realized_pnl).sum();
    // Long close: +100; short cover of 4 @ 112 covered @ 108: +16 => +116 total.
    assert_eq!(realized, dec!(116));
}
