//! Ports of the createDraftActivities tests in `draft-utils.test.ts`, of
//! `activity-type-mapping.test.ts`, and of the resolveCashActivityFields tests
//! in `review-draft-utils.test.ts` (inline in the mapper here, so they run
//! through it).
//!
//! Only the fields the mapper produces are asserted. Account resolution,
//! `validateDraft` status and errors, currency defaulting, `isExternal` for
//! CREDIT rows, asset candidate keys and `draftToActivityImport` stay in
//! TypeScript.

use super::interpret;
use crate::generic::fields::{
    ACTIVITY_TYPE, AMOUNT, CURRENCY, DATE, DESCRIPTION, FEE, ISIN, NOTES, QUANTITY, SUBTYPE,
    SYMBOL, TAX, UNIT_PRICE,
};
use crate::generic::{find_mapped_activity_type, OrderedMap};
use crate::{ActivityKind, Interpretation, StatementRow};

/// The test file's `headers`: date, activity type, amount, currency.
const BASE: [&str; 4] = [DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY];

/// A template mapping each field to the header of the same name, as the
/// TypeScript tests do with `ImportFormat` values.
fn identity_config(fields: &[&str], activity_mappings: &str, extra: &str) -> String {
    let field_mappings = fields
        .iter()
        .map(|field| format!(r#""{field}": "{field}""#))
        .collect::<Vec<_>>()
        .join(", ");
    let extra = if extra.is_empty() {
        String::new()
    } else {
        format!(", {extra}")
    };
    format!(
        r#"{{ "fieldMappings": {{ {field_mappings} }}, "activityMappings": {activity_mappings}{extra} }}"#
    )
}

/// `createDraftActivities` with headers named after their fields.
fn run(fields: &[&str], rows: &[&[&str]], activity_mappings: &str) -> Interpretation {
    run_with(fields, rows, activity_mappings, "")
}

fn run_with(
    fields: &[&str],
    rows: &[&[&str]],
    activity_mappings: &str,
    extra: &str,
) -> Interpretation {
    interpret(
        fields,
        rows,
        &identity_config(fields, activity_mappings, extra),
    )
}

/// `createSingleDraftWithMapping`.
fn single(row: &[&str], activity_mappings: &str) -> StatementRow {
    let mut result = run(&BASE, &[row], activity_mappings);
    assert_eq!(result.rows.len(), 1);
    result.rows.remove(0)
}

fn kinds(result: &Interpretation) -> Vec<Option<ActivityKind>> {
    result.rows.iter().map(|row| row.kind.clone()).collect()
}

fn subtypes(result: &Interpretation) -> Vec<Option<&str>> {
    result
        .rows
        .iter()
        .map(|row| row.subtype.as_deref())
        .collect()
}

// ---------------------------------------------------------------------------
// draft-utils.test.ts: createDraftActivities skipped rows
// ---------------------------------------------------------------------------

// from draft-utils.test.ts: "leaves out rows skipped in mapping and keeps the other rows' indexes"
#[test]
fn leaves_out_rows_skipped_in_mapping_and_keeps_the_other_rows_indexes() {
    let result = run_with(
        &BASE,
        &[
            &["2024-03-15", "WITHDRAWAL", "100.00", "USD"],
            &["2024-03-16", "WITHDRAWAL", "200.00", "USD"],
            &["2024-03-17", "WITHDRAWAL", "300.00", "USD"],
        ],
        "{}",
        r#""skippedRowIndexes": [1]"#,
    );
    let rows: Vec<(usize, Option<&str>)> = result
        .rows
        .iter()
        .map(|row| (row.source_row, row.amount.as_deref()))
        .collect();
    assert_eq!(rows, [(0, Some("100.00")), (2, Some("300.00"))]);
}

// ---------------------------------------------------------------------------
// draft-utils.test.ts: createDraftActivities explicit activity mapping
// ---------------------------------------------------------------------------

// from draft-utils.test.ts: "preserves an explicit CSV currency even when the resolved asset quote currency differs"
// (the CSV half; currencySource and asset resolution stay in TypeScript)
#[test]
fn preserves_an_explicit_csv_currency_even_when_the_resolved_asset_quote_currency_differs() {
    let result = run(
        &[
            DATE,
            ACTIVITY_TYPE,
            SYMBOL,
            QUANTITY,
            UNIT_PRICE,
            AMOUNT,
            FEE,
            CURRENCY,
        ],
        &[&[
            "2026-06-30",
            "BUY",
            "KWEB",
            "10",
            "28.50",
            "285.00",
            "0",
            "CAD",
        ]],
        r#"{ "BUY": ["BUY"] }"#,
    );
    assert_eq!(result.rows[0].currency.as_deref(), Some("CAD"));
}

// from draft-utils.test.ts: "carries provider config from symbol mapping into the final import payload"
#[test]
fn carries_provider_config_from_symbol_mapping_into_the_final_import_payload() {
    let result = run_with(
        &[DATE, ACTIVITY_TYPE, SYMBOL, QUANTITY, UNIT_PRICE, CURRENCY],
        &[&["2024-03-15", "BUY", "SHOP.TO", "1", "100", "CAD"]],
        r#"{ "BUY": ["BUY"] }"#,
        r#""symbolMappings": { "SHOP.TO": "SHOP" },
           "symbolMappingMeta": {
               "SHOP.TO": {
                   "exchangeMic": "XTSE",
                   "quoteCcy": "CAD",
                   "instrumentType": "EQUITY",
                   "providerId": "YAHOO",
                   "providerSymbol": "SHOP.TO"
               }
           }"#,
    );
    let row = &result.rows[0];
    assert_eq!(row.listing.provider_id.as_deref(), Some("YAHOO"));
    assert_eq!(row.listing.provider_symbol.as_deref(), Some("SHOP.TO"));
}

// from draft-utils.test.ts: "keeps explicitly mapped withdrawal labels when amount is positive"
#[test]
fn keeps_explicitly_mapped_withdrawal_labels_when_amount_is_positive() {
    let row = single(
        &["2024-03-15", "WITHDRAWAL", "1000.00", "USD"],
        r#"{ "WITHDRAWAL": ["WITHDRAWAL"] }"#,
    );
    assert_eq!(row.kind, Some(ActivityKind::Withdrawal));
    assert_eq!(row.amount.as_deref(), Some("1000.00"));
}

// from draft-utils.test.ts: "keeps explicitly mapped deposit labels when amount is negative"
#[test]
fn keeps_explicitly_mapped_deposit_labels_when_amount_is_negative() {
    let row = single(
        &["2024-03-15", "DEPOSIT", "-1000.00", "USD"],
        r#"{ "DEPOSIT": ["DEPOSIT"] }"#,
    );
    assert_eq!(row.kind, Some(ActivityKind::Deposit));
    assert_eq!(row.amount.as_deref(), Some("1000.00"));
}

// from draft-utils.test.ts: "uses a tax column as the cash amount for standalone tax activities"
#[test]
fn uses_a_tax_column_as_the_cash_amount_for_standalone_tax_activities() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY, TAX],
        &[&["2024-03-15", "TAX", "", "USD", "-58.22"]],
        r#"{ "TAX": ["TAX"] }"#,
    );
    let row = &result.rows[0];
    assert_eq!(row.kind, Some(ActivityKind::Tax));
    assert_eq!(row.amount.as_deref(), Some("58.22"));
    assert_eq!(row.tax, None);
}

// from draft-utils.test.ts: "does not infer transfer direction from sign"
#[test]
fn does_not_infer_transfer_direction_from_sign() {
    let row = single(
        &["2024-03-15", "TRANSFER", "-250.00", "USD"],
        r#"{ "TRANSFER_IN": ["TRANSFER"] }"#,
    );
    assert_eq!(row.kind, Some(ActivityKind::TransferIn));
    assert_eq!(row.amount.as_deref(), Some("250.00"));
}

// from draft-utils.test.ts: "infers Wealthsimple cash movement direction from signed amount"
#[test]
fn infers_wealthsimple_cash_movement_direction_from_signed_amount() {
    let result = run(
        &BASE,
        &[
            &["2022-11-01", "TRANSFER", "-1000", "CAD"],
            &["2023-04-04", "TRANSFER_TF", "-500", "CAD"],
            &["2025-01-03", "MoneyMovement", "400", "CAD"],
        ],
        r#"{ "DEPOSIT": ["TRANSFER", "TRANSFER_TF", "MoneyMovement"] }"#,
    );
    assert_eq!(result.rows.len(), 3);
    assert_eq!(
        kinds(&result),
        [
            Some(ActivityKind::Withdrawal),
            Some(ActivityKind::Withdrawal),
            Some(ActivityKind::Deposit),
        ]
    );
    let amounts: Vec<Option<&str>> = result.rows.iter().map(|r| r.amount.as_deref()).collect();
    assert_eq!(amounts, [Some("1000"), Some("500"), Some("400")]);
}

// from draft-utils.test.ts: "infers Wealthsimple trade direction from subtype before generic Trade mapping"
#[test]
fn infers_wealthsimple_trade_direction_from_subtype_before_generic_trade_mapping() {
    let result = run(
        &[
            DATE,
            ACTIVITY_TYPE,
            SUBTYPE,
            SYMBOL,
            QUANTITY,
            AMOUNT,
            CURRENCY,
        ],
        &[
            &[
                "2025-08-07",
                "Trade",
                "SELL",
                "AAPL",
                "-170",
                "36541.5",
                "USD",
            ],
            &["2025-08-08", "Trade", "BUY", "AAPL", "10", "-2000", "USD"],
            &["2025-08-09", "Trade", "", "MSFT", "-2", "600", "USD"],
            &[
                "2025-08-10",
                "Trade",
                "STO",
                "AAPL251219C00200000",
                "1",
                "500",
                "USD",
            ],
        ],
        r#"{ "BUY": ["Trade", "BUY"], "SELL": ["SELL"] }"#,
    );
    assert_eq!(result.rows.len(), 4);
    let rows = &result.rows;
    assert_eq!(rows[0].kind, Some(ActivityKind::Sell));
    assert_eq!(rows[0].subtype, None);
    assert_eq!(rows[0].quantity.as_deref(), Some("170"));
    assert_eq!(rows[0].amount.as_deref(), Some("36541.5"));
    assert_eq!(rows[1].kind, Some(ActivityKind::Buy));
    assert_eq!(rows[1].subtype, None);
    assert_eq!(rows[1].quantity.as_deref(), Some("10"));
    assert_eq!(rows[1].amount.as_deref(), Some("2000"));
    assert_eq!(rows[2].kind, Some(ActivityKind::Sell));
    assert_eq!(rows[2].quantity.as_deref(), Some("2"));
    assert_eq!(rows[2].amount.as_deref(), Some("600"));
    assert_eq!(rows[3].kind, Some(ActivityKind::Sell));
    assert_eq!(rows[3].subtype.as_deref(), Some("POSITION_OPEN"));
    assert_eq!(rows[3].quantity.as_deref(), Some("1"));
    assert_eq!(rows[3].amount.as_deref(), Some("500"));
}

// from draft-utils.test.ts: "infers stock short intent from raw activity type aliases"
#[test]
fn infers_stock_short_intent_from_raw_activity_type_aliases() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, QUANTITY, UNIT_PRICE, CURRENCY],
        &[
            &["2024-03-15", "SELL_SHORT", "AAPL", "1", "200", "USD"],
            &["2024-03-16", "BUY_TO_COVER", "AAPL", "1", "180", "USD"],
        ],
        "{}",
    );
    assert_eq!(result.rows.len(), 2);
    assert_eq!(
        kinds(&result),
        [Some(ActivityKind::Sell), Some(ActivityKind::Buy)]
    );
    assert_eq!(
        subtypes(&result),
        [Some("POSITION_OPEN"), Some("POSITION_CLOSE")]
    );
}

// from draft-utils.test.ts: "preserves raw stock short intent when mapped subtype column is blank"
#[test]
fn preserves_raw_stock_short_intent_when_mapped_subtype_column_is_blank() {
    let result = run(
        &[
            DATE,
            ACTIVITY_TYPE,
            SYMBOL,
            QUANTITY,
            UNIT_PRICE,
            CURRENCY,
            SUBTYPE,
        ],
        &[
            &["2024-03-15", "SELL_SHORT", "AAPL", "1", "200", "USD", ""],
            &[
                "2024-03-16",
                "BUY_TO_COVER",
                "AAPL",
                "1",
                "180",
                "USD",
                "   ",
            ],
        ],
        "{}",
    );
    assert_eq!(result.rows.len(), 2);
    assert_eq!(
        kinds(&result),
        [Some(ActivityKind::Sell), Some(ActivityKind::Buy)]
    );
    assert_eq!(
        subtypes(&result),
        [Some("POSITION_OPEN"), Some("POSITION_CLOSE")]
    );
}

// from draft-utils.test.ts: "infers Wealthsimple FxExchange transfer direction from signed amount"
#[test]
fn infers_wealthsimple_fxexchange_transfer_direction_from_signed_amount() {
    let result = run(
        &BASE,
        &[
            &["2026-01-07", "FxExchange", "32.93", "CAD"],
            &["2026-01-07", "FxExchange", "-24.33", "USD"],
        ],
        r#"{ "TRANSFER_IN": ["FxExchange"] }"#,
    );
    assert_eq!(result.rows.len(), 2);
    let rows = &result.rows;
    assert_eq!(rows[0].kind, Some(ActivityKind::TransferIn));
    assert_eq!(rows[0].amount.as_deref(), Some("32.93"));
    assert_eq!(rows[0].subtype.as_deref(), Some("FXEXCHANGE"));
    assert_eq!(rows[0].is_external, Some(false));
    assert_eq!(rows[1].kind, Some(ActivityKind::TransferOut));
    assert_eq!(rows[1].amount.as_deref(), Some("24.33"));
    assert_eq!(rows[1].subtype.as_deref(), Some("FXEXCHANGE"));
    assert_eq!(rows[1].is_external, Some(false));
}

// from draft-utils.test.ts: "infers Wealthsimple internal security transfer direction from signed quantity"
#[test]
fn infers_wealthsimple_internal_security_transfer_direction_from_signed_quantity() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, QUANTITY, AMOUNT, CURRENCY],
        &[
            &[
                "2025-03-02",
                "InternalSecurityTransfer",
                "MSFT",
                "10.0172",
                "3976.728228",
                "USD",
            ],
            &[
                "2023-02-20",
                "InternalSecurityTransfer",
                "MSFT",
                "-10",
                "-2580.6",
                "USD",
            ],
        ],
        r#"{ "TRANSFER_OUT": ["InternalSecurityTransfer"] }"#,
    );
    assert_eq!(result.rows.len(), 2);
    let rows = &result.rows;
    assert_eq!(rows[0].kind, Some(ActivityKind::TransferIn));
    assert_eq!(rows[0].quantity.as_deref(), Some("10.0172"));
    assert_eq!(rows[0].amount.as_deref(), Some("3976.728228"));
    assert_eq!(rows[0].is_external, Some(false));
    assert_eq!(rows[1].kind, Some(ActivityKind::TransferOut));
    assert_eq!(rows[1].quantity.as_deref(), Some("10"));
    assert_eq!(rows[1].amount.as_deref(), Some("2580.6"));
    assert_eq!(rows[1].is_external, Some(false));
}

// from draft-utils.test.ts: "does not serialize stale external flags for activities without boundary semantics"
// (the draft half; the payload conversion stays in TypeScript)
#[test]
fn does_not_serialize_stale_external_flags_for_activities_without_boundary_semantics() {
    let row = single(
        &["2024-03-15", "TRANSFER", "250.00", "USD"],
        r#"{ "TRANSFER_IN": ["TRANSFER"] }"#,
    );
    assert_eq!(row.is_external, Some(true));
}

// from draft-utils.test.ts: "imports an untyped cash credit without assigning refund or external-flow semantics"
#[test]
fn imports_an_untyped_cash_credit_without_assigning_refund_or_external_flow_semantics() {
    let row = single(
        &["2024-03-15", "CREDIT", "100.00", "USD"],
        r#"{ "CREDIT": ["CREDIT"] }"#,
    );
    assert_eq!(row.kind, Some(ActivityKind::Credit));
    assert_eq!(row.subtype, None);
    assert_eq!(row.is_external, None);
}

// from draft-utils.test.ts: "infers external boundaries from unambiguous cash-account reversal labels"
// (the subtype half; the boundary is inferred in TypeScript from the account type)
#[test]
fn infers_external_boundaries_from_unambiguous_cash_account_reversal_labels() {
    let result = run(
        &BASE,
        &[
            &["2024-03-15", "MERCHANT REFUND", "25.00", "USD"],
            &["2024-03-15", "CASH BACK", "25.00", "USD"],
            &["2024-03-15", "REIMBURSEMENT", "25.00", "USD"],
        ],
        r#"{ "CREDIT": ["MERCHANT REFUND", "CASH BACK", "REIMBURSEMENT"] }"#,
    );
    assert_eq!(
        subtypes(&result),
        [Some("REFUND"), Some("BONUS"), Some("REIMBURSEMENT")]
    );
}

#[test]
fn explicit_reward_labels_use_bonus_and_respect_the_subtype_column() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, AMOUNT, SUBTYPE, DESCRIPTION],
        &[
            &["2024-03-15", "REWARDS", "25", "", ""],
            &["2024-03-15", "STATEMENT CREDIT", "25", "Cash back", ""],
            &["2024-03-15", "REWARDS", "25", "REFUND", ""],
            &["2024-03-15", "CREDIT", "25", "", "Cashback"],
            &["2024-03-15", "STATEMENT CREDIT", "25", "", "Rewards"],
            &["2024-03-15", "REWARDS", "25", "Statement credit", ""],
            &["2024-03-15", "REWARDS", "25", "Credit adjustment", ""],
            &["2024-03-15", "CREDIT", "25", "Statement credit", ""],
            &["2024-03-15", "PAYMENT", "25", "Rewards", ""],
        ],
        r#"{ "CREDIT": ["CREDIT", "REWARDS", "STATEMENT CREDIT"], "TRANSFER_IN": ["PAYMENT"] }"#,
    );
    assert_eq!(
        subtypes(&result)[..8],
        [
            Some("BONUS"),
            Some("BONUS"),
            Some("REFUND"),
            None,
            Some("REFUND"),
            Some("BONUS"),
            Some("BONUS"),
            Some("REFUND")
        ]
    );
    assert_eq!(result.rows[8].kind, Some(ActivityKind::TransferIn));
}

#[test]
fn purchase_reversals_keep_their_meaning_when_credit_labels_conflict() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, AMOUNT, SUBTYPE],
        &[
            &["2024-03-15", "REFUND", "25", "BONUS"],
            &["2024-03-15", "REIMBURSEMENT", "25", "BONUS"],
            &["2024-03-15", "REIMBURSEMENT", "25", "REFUND"],
            &["2024-03-15", "REBATE", "25", "REWARDS"],
        ],
        r#"{ "CREDIT": ["REFUND", "REIMBURSEMENT", "REBATE"] }"#,
    );
    assert_eq!(
        subtypes(&result),
        [
            Some("REFUND"),
            Some("REIMBURSEMENT"),
            Some("REIMBURSEMENT"),
            Some("REBATE")
        ]
    );
}

// from draft-utils.test.ts: "keeps ambiguous cash-account refund and rebate labels internal by default"
// (the subtype half; the boundary is inferred in TypeScript)
#[test]
fn keeps_ambiguous_cash_account_refund_and_rebate_labels_internal_by_default() {
    let result = run(
        &BASE,
        &[
            &["2024-03-15", "REFUND", "25.00", "USD"],
            &["2024-03-15", "REBATE", "25.00", "USD"],
        ],
        r#"{ "CREDIT": ["REFUND", "REBATE"] }"#,
    );
    assert_eq!(subtypes(&result), [Some("REFUND"), Some("REBATE")]);
    assert!(result.rows.iter().all(|row| row.is_external.is_none()));
}

// from draft-utils.test.ts: "shows the BONUS default and preserves an explicit false import override"
// (the subtype half; the BONUS boundary default is TypeScript's)
#[test]
fn shows_the_bonus_default_and_preserves_an_explicit_false_import_override() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY, SUBTYPE],
        &[&["2024-03-15", "CREDIT", "25.00", "USD", "BONUS"]],
        r#"{ "CREDIT": ["CREDIT"] }"#,
    );
    assert_eq!(result.rows[0].subtype.as_deref(), Some("BONUS"));
}

// from draft-utils.test.ts: "keeps the same refund internal when imported into a securities account"
// (the subtype half)
#[test]
fn keeps_the_same_refund_internal_when_imported_into_a_securities_account() {
    let row = single(
        &["2024-03-15", "REFUND", "25.00", "USD"],
        r#"{ "CREDIT": ["REFUND"] }"#,
    );
    assert_eq!(row.subtype.as_deref(), Some("REFUND"));
    assert_eq!(row.is_external, None);
}

// from draft-utils.test.ts: "accepts a positive split ratio from the amount column"
// (the amount half; status and errors are validateDraft's)
#[test]
fn accepts_a_positive_split_ratio_from_the_amount_column() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, AMOUNT, CURRENCY],
        &[&["2024-05-15", "SPLIT", "NVDA", "3", "USD"]],
        r#"{ "SPLIT": ["SPLIT"] }"#,
    );
    assert_eq!(result.rows[0].amount.as_deref(), Some("3"));
}

// from draft-utils.test.ts: "keeps Wealthsimple split rows in review when the ratio amount is blank"
// (the parsed fields; status and errors are validateDraft's)
#[test]
fn keeps_wealthsimple_split_rows_in_review_when_the_ratio_amount_is_blank() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, QUANTITY, AMOUNT, CURRENCY],
        &[&["2020-08-31", "SPLIT", "AAPL", "3", "", ""]],
        r#"{ "SPLIT": ["SPLIT"] }"#,
    );
    let row = &result.rows[0];
    assert_eq!(row.kind, Some(ActivityKind::Split));
    assert_eq!(row.quantity.as_deref(), Some("3"));
    assert_eq!(row.amount, None);
}

// from draft-utils.test.ts: "marks rows as invalid until the activity type is explicitly mapped"
// (the activity type half; the error is validateDraft's)
#[test]
fn marks_rows_as_invalid_until_the_activity_type_is_explicitly_mapped() {
    let row = single(&["2024-03-15", "WITHDRAWAL", "1000.00", "USD"], "{}");
    assert_eq!(row.kind, None);
}

// from draft-utils.test.ts: "keeps mismatched known subtype labels as inert metadata"
#[test]
fn keeps_mismatched_known_subtype_labels_as_inert_metadata() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, AMOUNT, CURRENCY, SUBTYPE],
        &[&[
            "2024-03-15",
            "DIVIDEND",
            "AAPL",
            "100",
            "USD",
            "STAKING_REWARD",
        ]],
        r#"{ "DIVIDEND": ["DIVIDEND"] }"#,
    );
    assert_eq!(result.rows[0].subtype.as_deref(), Some("STAKING_REWARD"));
}

// from draft-utils.test.ts: "preserves unknown provider subtype labels without separator normalization"
#[test]
fn preserves_unknown_provider_subtype_labels_without_separator_normalization() {
    let provider_subtype = "Broker Label-Test";
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, AMOUNT, CURRENCY, SUBTYPE],
        &[&[
            "2024-03-15",
            "DIVIDEND",
            "AAPL",
            "100",
            "USD",
            provider_subtype,
        ]],
        r#"{ "DIVIDEND": ["DIVIDEND"] }"#,
    );
    assert_eq!(result.rows[0].subtype.as_deref(), Some(provider_subtype));
}

// from draft-utils.test.ts: "clears broker subtype labels that mirror the activity type"
#[test]
fn clears_broker_subtype_labels_that_mirror_the_activity_type() {
    let result = run(
        &[DATE, ACTIVITY_TYPE, SYMBOL, AMOUNT, CURRENCY, SUBTYPE],
        &[&["2024-03-15", "DIVIDEND", "AAPL", "100", "USD", "DIVIDEND"]],
        r#"{ "DIVIDEND": ["DIVIDEND"] }"#,
    );
    assert_eq!(result.rows[0].subtype, None);
}

// from draft-utils.test.ts: "canonicalizes position intent subtype aliases without treating them as errors"
#[test]
fn canonicalizes_position_intent_subtype_aliases_without_treating_them_as_errors() {
    let result = run(
        &[
            DATE,
            ACTIVITY_TYPE,
            SYMBOL,
            QUANTITY,
            UNIT_PRICE,
            CURRENCY,
            SUBTYPE,
        ],
        &[&[
            "2024-03-15",
            "BUY",
            "AAPL251219C00200000",
            "1",
            "5",
            "USD",
            "BUY_TO_OPEN",
        ]],
        r#"{ "BUY": ["BUY"] }"#,
    );
    assert_eq!(result.rows[0].subtype.as_deref(), Some("POSITION_OPEN"));
}

// from draft-utils.test.ts: "canonicalizes stock short subtype aliases"
#[test]
fn canonicalizes_stock_short_subtype_aliases() {
    let result = run(
        &[
            DATE,
            ACTIVITY_TYPE,
            SYMBOL,
            QUANTITY,
            UNIT_PRICE,
            CURRENCY,
            SUBTYPE,
        ],
        &[&[
            "2024-03-15",
            "SELL",
            "AAPL",
            "1",
            "200",
            "USD",
            "SELL_SHORT",
        ]],
        r#"{ "SELL": ["SELL"] }"#,
    );
    assert_eq!(result.rows[0].subtype.as_deref(), Some("POSITION_OPEN"));
}

// from draft-utils.test.ts: "accepts charges for credit card imports"
// (the activity type half; the profile check is validateDraft's)
#[test]
fn accepts_charges_for_credit_card_imports() {
    let row = single(
        &["2024-03-15", "CHARGE", "1000.00", "USD"],
        r#"{ "WITHDRAWAL": ["CHARGE"] }"#,
    );
    assert_eq!(row.kind, Some(ActivityKind::Withdrawal));
}

// from draft-utils.test.ts: "ignores stale investment columns for transaction import profiles"
// (the transaction profile reaches the mapper as `ignoreAssetFields`)
#[test]
fn ignores_stale_investment_columns_for_transaction_import_profiles() {
    let result = run_with(
        &[DATE, ACTIVITY_TYPE, SYMBOL, QUANTITY, AMOUNT, CURRENCY],
        &[&["2024-03-15", "PURCHASE", "Starbucks", "1", "1000.00", "USD"]],
        r#"{ "WITHDRAWAL": ["PURCHASE"] }"#,
        r#""ignoreAssetFields": true"#,
    );
    let row = &result.rows[0];
    assert_eq!(row.kind, Some(ActivityKind::Withdrawal));
    assert_eq!(row.symbol, None);
    assert_eq!(row.quantity, None);
    assert_eq!(row.amount.as_deref(), Some("1000.00"));
}

// ---------------------------------------------------------------------------
// draft-utils.test.ts: createDraftActivities ISIN fallback for a name in Symbol
// ---------------------------------------------------------------------------

const FUND_HEADERS: [&str; 6] = ["Date", "Type", "Name", "ISIN", "Quantity", "Price"];
const FUND: &str = "PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN";

fn fund_config(activity_mappings: &str, symbol_mappings: &str) -> String {
    format!(
        r#"{{
            "fieldMappings": {{
                "{DATE}": "Date",
                "{ACTIVITY_TYPE}": "Type",
                "{SYMBOL}": "Name",
                "{ISIN}": "ISIN",
                "{QUANTITY}": "Quantity",
                "{UNIT_PRICE}": "Price"
            }},
            "activityMappings": {activity_mappings},
            "symbolMappings": {symbol_mappings}
        }}"#
    )
}

/// `draftFor` in the TypeScript test.
fn draft_for(row: &[&str], symbol_mappings: &str) -> StatementRow {
    let mut result = interpret(
        &FUND_HEADERS,
        &[row],
        &fund_config(r#"{ "BUY": ["buy"] }"#, symbol_mappings),
    );
    assert_eq!(result.rows.len(), 1);
    result.rows.remove(0)
}

// from draft-utils.test.ts: "resolves by the valid ISIN and keeps the name"
#[test]
fn resolves_by_the_valid_isin_and_keeps_the_name() {
    let row = draft_for(
        &["2026-10-01", "buy", FUND, "INF879O01027", "10", "90"],
        "{}",
    );
    assert_eq!(row.symbol.as_deref(), Some("INF879O01027"));
    assert_eq!(row.name.as_deref(), Some(FUND));
    assert_eq!(row.isin.as_deref(), Some("INF879O01027"));
}

// from draft-utils.test.ts: "lets a symbol mapping win over the ISIN"
#[test]
fn lets_a_symbol_mapping_win_over_the_isin() {
    let row = draft_for(
        &["2026-10-01", "buy", FUND, "INF879O01027", "10", "90"],
        &format!(r#"{{ "{FUND}": "0P0000XVAA.BO" }}"#),
    );
    assert_eq!(row.symbol.as_deref(), Some("0P0000XVAA.BO"));
    assert_eq!(row.name, None);
}

// from draft-utils.test.ts: "sends only security transfers with a quantity or price to asset review for %s"
// (the symbol half; buildImportAssetCandidateFromDraft stays in TypeScript.
// The fund row only takes its ISIN when the row resolves an asset.)
#[test]
fn sends_only_security_transfers_with_a_quantity_or_price_to_asset_review() {
    for activity_type in ["TRANSFER_IN", "TRANSFER_OUT"] {
        let result = interpret(
            &FUND_HEADERS,
            &[
                &["2026-10-01", activity_type, "MSFT", "", "0.692", ""],
                &["2026-10-02", activity_type, FUND, "INF879O01027", "", "90"],
                &["2026-10-03", activity_type, "CASH:USD", "", "1", ""],
                &["2026-10-04", activity_type, "AAPL", "", "0", "0"],
            ],
            &fund_config(
                &format!(r#"{{ "{activity_type}": ["{activity_type}"] }}"#),
                "{}",
            ),
        );
        let rows = &result.rows;
        assert_eq!(rows[0].symbol.as_deref(), Some("MSFT"), "{activity_type}");
        assert_eq!(
            rows[1].symbol.as_deref(),
            Some("INF879O01027"),
            "{activity_type}"
        );
        assert_eq!(rows[3].symbol.as_deref(), Some("AAPL"), "{activity_type}");
    }
}

// from draft-utils.test.ts: "keeps cash and placeholder symbols out of asset resolution for %s"
// (the symbol half; buildImportAssetCandidateFromDraft stays in TypeScript)
#[test]
fn keeps_cash_and_placeholder_symbols_out_of_asset_resolution() {
    for activity_type in ["DIVIDEND", "ADJUSTMENT"] {
        for symbol in ["$CASH-USD", "----"] {
            let result = interpret(
                &FUND_HEADERS,
                &[&[
                    "2026-10-01",
                    activity_type,
                    symbol,
                    "US0378331005",
                    "1",
                    "10",
                ]],
                &fund_config(
                    &format!(r#"{{ "{activity_type}": ["{activity_type}"] }}"#),
                    "{}",
                ),
            );
            let row = &result.rows[0];
            assert_eq!(
                row.symbol.as_deref(),
                Some(symbol),
                "{activity_type} {symbol}"
            );
            assert_eq!(row.name, None, "{activity_type} {symbol}");
        }
    }
}

// from draft-utils.test.ts: "keeps a Symbol's instrument prefix when it resolves by the ISIN"
#[test]
fn keeps_a_symbols_instrument_prefix_when_it_resolves_by_the_isin() {
    let row = draft_for(
        &[
            "2026-10-01",
            "buy",
            "bond:Example Treasury Note",
            "US912810TH14",
            "1",
            "100",
        ],
        "{}",
    );
    assert_eq!(row.symbol.as_deref(), Some("US912810TH14"));
    assert_eq!(row.instrument_type.as_deref(), Some("BOND"));
    assert_eq!(row.name.as_deref(), Some("Example Treasury Note"));
}

// from draft-utils.test.ts: "keeps a valid Symbol and a name with an invalid ISIN"
#[test]
fn keeps_a_valid_symbol_and_a_name_with_an_invalid_isin() {
    let row = draft_for(
        &["2026-10-01", "buy", "AAPL", "US0378331005", "1", "200"],
        "{}",
    );
    assert_eq!(row.symbol.as_deref(), Some("AAPL"));

    let invalid = draft_for(
        &["2026-10-01", "buy", FUND, "INF879O01028", "10", "90"],
        "{}",
    );
    assert_eq!(invalid.symbol.as_deref(), Some(FUND));
    assert_eq!(invalid.name, None);
}

// ---------------------------------------------------------------------------
// activity-type-mapping.test.ts
// ---------------------------------------------------------------------------

type Mappings = OrderedMap<Option<Vec<String>>>;

fn mappings(json: &str) -> Mappings {
    serde_json::from_str(json).unwrap()
}

/// Every activity type but UNKNOWN, in `ActivityType` order.
const ACTIVITY_TYPES: [&str; 13] = [
    "BUY",
    "SELL",
    "SPLIT",
    "DIVIDEND",
    "INTEREST",
    "DEPOSIT",
    "WITHDRAWAL",
    "TRANSFER_IN",
    "TRANSFER_OUT",
    "FEE",
    "TAX",
    "CREDIT",
    "ADJUSTMENT",
];

/// `createDefaultActivityTemplate().activityMappings`: each type maps its
/// own label.
fn default_template_mappings() -> Mappings {
    ACTIVITY_TYPES
        .iter()
        .map(|kind| (kind.to_string(), Some(vec![kind.to_string()])))
        .collect()
}

// from activity-type-mapping.test.ts: "treats exact canonical %s labels as explicit identity mappings"
#[test]
fn treats_exact_canonical_labels_as_explicit_identity_mappings() {
    let defaults = default_template_mappings();
    for kind in ACTIVITY_TYPES {
        assert_eq!(find_mapped_activity_type(kind, &defaults), Some(kind));
    }
}

// from activity-type-mapping.test.ts: "does not infer non-canonical labels without explicit mappings"
#[test]
fn does_not_infer_non_canonical_labels_without_explicit_mappings() {
    let empty = mappings("{}");
    assert_eq!(find_mapped_activity_type("TRANSFER OUT", &empty), None);
    assert_eq!(find_mapped_activity_type("PURCHASE", &empty), None);
    assert_eq!(find_mapped_activity_type("DIV", &empty), None);
}

// from activity-type-mapping.test.ts: "requires exact explicit label matches"
#[test]
fn requires_exact_explicit_label_matches() {
    assert_eq!(
        find_mapped_activity_type(
            "DIVIDEND QUALIFIED",
            &mappings(r#"{ "DIVIDEND": ["DIVIDEND"] }"#)
        ),
        None
    );
}

// from activity-type-mapping.test.ts: "lets explicit mappings override matching labels"
#[test]
fn lets_explicit_mappings_override_matching_labels() {
    assert_eq!(
        find_mapped_activity_type(
            "TRANSFER OUT",
            &mappings(r#"{ "DEPOSIT": ["TRANSFER OUT"] }"#)
        ),
        Some("DEPOSIT")
    );
}

// from activity-type-mapping.test.ts: "preserves legacy truncated mappings when the old prefix cuts mid-label"
#[test]
fn preserves_legacy_truncated_mappings_when_the_old_prefix_cuts_mid_label() {
    assert_eq!(
        find_mapped_activity_type(
            "DIVIDEND QUALIFIED",
            &mappings(r#"{ "DIVIDEND": ["DIVIDEND_QUA"] }"#)
        ),
        Some("DIVIDEND")
    );
}

// from activity-type-mapping.test.ts: "does not treat exact 12-character labels as legacy prefixes"
#[test]
fn does_not_treat_exact_12_character_labels_as_legacy_prefixes() {
    assert_eq!(
        find_mapped_activity_type(
            "TRANSFER OUT FEE",
            &mappings(r#"{ "TRANSFER_OUT": ["TRANSFER_OUT"] }"#)
        ),
        None
    );
}

// from activity-type-mapping.test.ts: "treats the selected template as the source of truth"
#[test]
fn treats_the_selected_template_as_the_source_of_truth() {
    assert_eq!(
        find_mapped_activity_type("BUY", &mappings(r#"{ "DIVIDEND": ["DIV"] }"#)),
        None
    );
}

// ---------------------------------------------------------------------------
// review-draft-utils.test.ts: resolveCashActivityFields
// ---------------------------------------------------------------------------

/// `resolveCashActivityFields(type, quantity, amount, unitPrice, subtype)`,
/// run through the mapper; returns the row's (quantity, amount).
fn resolve_cash_fields(
    activity_type: Option<&str>,
    quantity: Option<&str>,
    amount: Option<&str>,
    unit_price: Option<&str>,
    subtype: Option<&str>,
) -> (Option<String>, Option<String>) {
    let activity_mappings = match activity_type {
        Some(kind) => format!(r#"{{ "{kind}": ["{kind}"] }}"#),
        None => "{}".to_string(),
    };
    let result = run(
        &[ACTIVITY_TYPE, QUANTITY, AMOUNT, UNIT_PRICE, SUBTYPE],
        &[&[
            activity_type.unwrap_or(""),
            quantity.unwrap_or(""),
            amount.unwrap_or(""),
            unit_price.unwrap_or(""),
            subtype.unwrap_or(""),
        ]],
        &activity_mappings,
    );
    let row = &result.rows[0];
    (row.quantity.clone(), row.amount.clone())
}

const CASH_TYPES: [&str; 7] = [
    "TAX",
    "FEE",
    "DIVIDEND",
    "INTEREST",
    "DEPOSIT",
    "WITHDRAWAL",
    "CREDIT",
];

fn some(value: &str) -> Option<String> {
    Some(value.to_string())
}

// from review-draft-utils.test.ts: "should swap for %s when amount is missing, quantity present, no unit price"
#[test]
fn should_swap_when_amount_is_missing_quantity_present_no_unit_price() {
    for kind in CASH_TYPES {
        assert_eq!(
            resolve_cash_fields(Some(kind), Some("58.22"), None, None, None),
            (None, some("58.22")),
            "{kind}"
        );
    }
}

// from review-draft-utils.test.ts: "should swap for %s when amount is '0', quantity present, no unit price"
#[test]
fn should_swap_when_amount_is_0_quantity_present_no_unit_price() {
    for kind in CASH_TYPES {
        assert_eq!(
            resolve_cash_fields(Some(kind), Some("190.00"), Some("0"), None, None),
            (None, some("190.00")),
            "{kind}"
        );
    }
}

// from review-draft-utils.test.ts: "should not swap for BUY/SELL (non-cash types)"
#[test]
fn should_not_swap_for_buy_sell_non_cash_types() {
    assert_eq!(
        resolve_cash_fields(Some("BUY"), Some("10"), None, None, None),
        (some("10"), None)
    );
}

// from review-draft-utils.test.ts: "should not swap when amount already has a value"
#[test]
fn should_not_swap_when_amount_already_has_a_value() {
    assert_eq!(
        resolve_cash_fields(Some("TAX"), Some("10"), Some("58.22"), None, None),
        (some("10"), some("58.22"))
    );
}

// from review-draft-utils.test.ts: "should not swap when unit price is present (real qty * price)"
#[test]
fn should_not_swap_when_unit_price_is_present_real_qty_times_price() {
    assert_eq!(
        resolve_cash_fields(Some("DIVIDEND"), Some("10"), None, Some("5.00"), None),
        (some("10"), None)
    );
}

// from review-draft-utils.test.ts: "should not swap staking reward quantity into cash amount"
#[test]
fn should_not_swap_staking_reward_quantity_into_cash_amount() {
    assert_eq!(
        resolve_cash_fields(
            Some("INTEREST"),
            Some("0.25"),
            None,
            None,
            Some("STAKING_REWARD")
        ),
        (some("0.25"), None)
    );
}

// from review-draft-utils.test.ts: "should not swap when quantity is also missing"
#[test]
fn should_not_swap_when_quantity_is_also_missing() {
    assert_eq!(
        resolve_cash_fields(Some("TAX"), None, None, None, None),
        (None, None)
    );
}

// from review-draft-utils.test.ts: "should not swap when activity type is undefined"
#[test]
fn should_not_swap_when_activity_type_is_undefined() {
    assert_eq!(
        resolve_cash_fields(None, Some("58.22"), None, None, None),
        (some("58.22"), None)
    );
}

// from review-draft-utils.test.ts: "should not swap for SPLIT"
#[test]
fn should_not_swap_for_split() {
    assert_eq!(
        resolve_cash_fields(Some("SPLIT"), Some("20"), None, None, None),
        (some("20"), None)
    );
}

// from review-draft-utils.test.ts: "should not swap for TRANSFER_IN/OUT"
#[test]
fn should_not_swap_for_transfer_in_out() {
    assert_eq!(
        resolve_cash_fields(Some("TRANSFER_IN"), Some("100"), None, None, None),
        (some("100"), None)
    );
}

// from review-draft-utils.test.ts: "should handle Bond Interest with amount in quantity column"
#[test]
fn should_handle_bond_interest_with_amount_in_quantity_column() {
    assert_eq!(
        resolve_cash_fields(Some("INTEREST"), Some("190.00"), None, None, None),
        (None, some("190.00"))
    );
}

// from review-draft-utils.test.ts: "should handle Foreign Tax Paid with amount in quantity column"
#[test]
fn should_handle_foreign_tax_paid_with_amount_in_quantity_column() {
    assert_eq!(
        resolve_cash_fields(Some("TAX"), Some("58.22"), None, None, None),
        (None, some("58.22"))
    );
}

// ---------------------------------------------------------------------------
// draft-utils.test.ts: createDraftActivities statement text and notes
// ---------------------------------------------------------------------------

/// A template over `headers` with the given field mappings, as JSON.
fn text_config(field_mappings: &str) -> String {
    format!(
        r#"{{ "fieldMappings": {{ "date": "date", "activityType": "activityType", "amount": "amount", "currency": "currency", {field_mappings} }}, "activityMappings": {{}} }}"#
    )
}

fn text_rows(headers: &[&str], rows: &[&[&str]], field_mappings: &str) -> Vec<StatementRow> {
    interpret(headers, rows, &text_config(field_mappings)).rows
}

const TEXT_HEADERS: [&str; 6] = [DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY, DESCRIPTION, NOTES];
const TEXT_MAPPING: &str = r#""description": "description", "notes": "notes""#;

// from draft-utils.test.ts: "keeps a description-only row's text out of the notes"
#[test]
fn keeps_a_description_only_rows_text_out_of_the_notes() {
    let rows = text_rows(
        &TEXT_HEADERS,
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            "CARD TESCO 3021",
            "",
        ]],
        TEXT_MAPPING,
    );
    assert_eq!(rows[0].description.as_deref(), Some("CARD TESCO 3021"));
    assert_eq!(rows[0].comment.as_deref(), Some(""));
}

// from draft-utils.test.ts: "fills a notes column apart from the description"
#[test]
fn fills_a_notes_column_apart_from_the_description() {
    let rows = text_rows(
        &TEXT_HEADERS,
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            "CARD TESCO 3021",
            "Weekly shop",
        ]],
        TEXT_MAPPING,
    );
    assert_eq!(rows[0].description.as_deref(), Some("CARD TESCO 3021"));
    assert_eq!(rows[0].comment.as_deref(), Some("Weekly shop"));
}

// from draft-utils.test.ts: "sends a blank description cell as empty, and no description column as none"
#[test]
fn sends_a_blank_description_cell_as_empty_and_no_description_column_as_none() {
    let rows = text_rows(
        &TEXT_HEADERS,
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            "  ",
            "Weekly shop",
        ]],
        TEXT_MAPPING,
    );
    assert_eq!(rows[0].description.as_deref(), Some(""));

    let rows = text_rows(
        &BASE,
        &[&["2024-03-15", "WITHDRAWAL", "12.40", "USD"]],
        r#""symbol": "symbol""#,
    );
    assert_eq!(rows[0].description, None);
    assert_eq!(rows[0].payee, None);
    assert_eq!(rows[0].comment, None);
}

// from draft-utils.test.ts: "sends blank notes as empty also from a fallback list, and drops a CRLF ending"
#[test]
fn sends_blank_notes_as_empty_also_from_a_fallback_list_and_drops_a_crlf_ending() {
    let rows = text_rows(
        &[
            DATE,
            ACTIVITY_TYPE,
            AMOUNT,
            CURRENCY,
            "Notes",
            "Memo",
            "Description",
        ],
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            " ",
            "",
            "CARD TESCO 3021\r",
        ]],
        r#""notes": ["Notes", "Memo"], "description": "Description""#,
    );
    assert_eq!(rows[0].comment.as_deref(), Some(""));
    assert_eq!(rows[0].description.as_deref(), Some("CARD TESCO 3021"));
}

// from draft-utils.test.ts: "sends the payee as given, apart from the description, and a blank cell as empty"
#[test]
fn sends_the_payee_as_given_apart_from_the_description_and_a_blank_cell_as_empty() {
    let rows = text_rows(
        &[
            DATE,
            ACTIVITY_TYPE,
            AMOUNT,
            CURRENCY,
            "Merchant",
            "Description",
        ],
        &[
            &[
                "2024-03-15",
                "WITHDRAWAL",
                "12.40",
                "USD",
                " Cafe  Nero ",
                "CARD 3021",
            ],
            &["2024-03-15", "WITHDRAWAL", "12.40", "USD", " ", "CARD 3021"],
        ],
        r#""payee": "Merchant", "description": "Description""#,
    );
    assert_eq!(rows[0].payee.as_deref(), Some(" Cafe  Nero "));
    assert_eq!(rows[0].description.as_deref(), Some("CARD 3021"));
    assert_eq!(rows[1].payee.as_deref(), Some(""));
    assert_eq!(rows[1].description.as_deref(), Some("CARD 3021"));
}

// from draft-utils.test.ts: "keeps the statement text as given, also from a fallback column"
#[test]
fn keeps_the_statement_text_as_given_also_from_a_fallback_column() {
    let rows = text_rows(
        &[DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY, "Memo", "Details"],
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            "",
            "  CARD TESCO  3021 ",
        ]],
        r#""description": ["Memo", "Details"]"#,
    );
    assert_eq!(rows[0].description.as_deref(), Some("  CARD TESCO  3021 "));
}

/// A template saved before notes had a field of their own maps the
/// statement's text as the comment; it fills the description.
#[test]
fn a_legacy_comment_mapping_fills_the_description() {
    let rows = text_rows(
        &[DATE, ACTIVITY_TYPE, AMOUNT, CURRENCY, "Memo"],
        &[&[
            "2024-03-15",
            "WITHDRAWAL",
            "12.40",
            "USD",
            "CARD TESCO 3021",
        ]],
        r#""comment": "Memo""#,
    );
    assert_eq!(rows[0].description.as_deref(), Some("CARD TESCO 3021"));
    assert_eq!(rows[0].comment, None);
}
