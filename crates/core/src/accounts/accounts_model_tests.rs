//! Tests for account domain models including TrackingMode.

#[cfg(test)]
mod tests {
    use crate::accounts::{
        meta_with_spending_choice, normalize_account_number, Account, AccountAccountingSettings,
        AccountUpdate, NewAccount, TrackingMode, ACCOUNT_NUMBER_MAX_CHARS,
    };
    use chrono::NaiveDateTime;

    // ==================== TrackingMode Serialization Tests ====================

    #[test]
    fn test_tracking_mode_serialization() {
        assert_eq!(
            serde_json::to_string(&TrackingMode::Transactions).unwrap(),
            "\"TRANSACTIONS\""
        );
        assert_eq!(
            serde_json::to_string(&TrackingMode::Holdings).unwrap(),
            "\"HOLDINGS\""
        );
        assert_eq!(
            serde_json::to_string(&TrackingMode::NotSet).unwrap(),
            "\"NOT_SET\""
        );
    }

    #[test]
    fn test_tracking_mode_deserialization() {
        assert_eq!(
            serde_json::from_str::<TrackingMode>("\"TRANSACTIONS\"").unwrap(),
            TrackingMode::Transactions
        );
        assert_eq!(
            serde_json::from_str::<TrackingMode>("\"HOLDINGS\"").unwrap(),
            TrackingMode::Holdings
        );
        assert_eq!(
            serde_json::from_str::<TrackingMode>("\"NOT_SET\"").unwrap(),
            TrackingMode::NotSet
        );
    }

    #[test]
    fn test_tracking_mode_default() {
        let mode = TrackingMode::default();
        assert_eq!(mode, TrackingMode::NotSet);
    }

    // ==================== Account tracking_mode Field Tests ====================

    #[test]
    fn test_account_tracking_mode_default() {
        let account = Account::default();
        assert_eq!(account.tracking_mode, TrackingMode::NotSet);
    }

    #[test]
    fn test_account_tracking_mode_transactions() {
        let account = create_test_account(TrackingMode::Transactions);
        assert_eq!(account.tracking_mode, TrackingMode::Transactions);
    }

    #[test]
    fn test_account_tracking_mode_holdings() {
        let account = create_test_account(TrackingMode::Holdings);
        assert_eq!(account.tracking_mode, TrackingMode::Holdings);
    }

    #[test]
    fn test_account_is_archived_default() {
        let account = Account::default();
        assert!(!account.is_archived);
    }

    #[test]
    fn cash_accounts_and_cards_are_in_spending_until_left_out() {
        let included = |account_type: &str, meta: Option<&str>| {
            Account {
                account_type: account_type.to_string(),
                meta: meta.map(str::to_string),
                ..Account::default()
            }
            .is_included_in_spending()
        };
        for account_type in ["CASH", "CREDIT_CARD"] {
            for meta in [
                None,
                Some(""),
                Some("not json"),
                Some(r#"{"includeIn":{}}"#),
            ] {
                assert!(included(account_type, meta), "{account_type} {meta:?}");
            }
            assert!(!included(
                account_type,
                Some(r#"{"includeIn":{"spending":false}}"#)
            ));
        }
        assert!(!included("SECURITIES", None));
        assert!(!included(
            "SECURITIES",
            Some(r#"{"includeIn":{"spending":true}}"#)
        ));
    }

    #[test]
    fn storing_the_spending_choice_keeps_the_other_meta() {
        let stored = |meta: Option<&str>, included: bool| {
            serde_json::from_str::<serde_json::Value>(&meta_with_spending_choice(meta, included))
                .unwrap()
        };
        assert_eq!(
            stored(
                Some(
                    r#"{"allocation":{"cashCategoryId":"EQUITY"},"includeIn":{"netWorth":false}}"#
                ),
                false
            ),
            serde_json::json!({
                "allocation": {"cashCategoryId": "EQUITY"},
                "includeIn": {"netWorth": false, "spending": false}
            })
        );
        for unreadable in [None, Some(""), Some("not json"), Some("[1]")] {
            assert_eq!(
                stored(unreadable, true),
                serde_json::json!({"includeIn": {"spending": true}})
            );
        }
    }

    #[test]
    fn cash_allocation_category_id_parses_meta() {
        let account = Account {
            meta: Some(r#"{"allocation":{"cashCategoryId":"FIXED_INCOME"}}"#.to_string()),
            ..Account::default()
        };
        assert_eq!(
            account.cash_allocation_category_id(),
            Some("FIXED_INCOME".to_string())
        );
    }

    #[test]
    fn cash_allocation_category_id_none_when_missing() {
        let account = Account {
            meta: Some(r#"{"accountingSettings":{}}"#.to_string()),
            ..Account::default()
        };
        assert_eq!(account.cash_allocation_category_id(), None);
    }

    #[test]
    fn cash_allocation_category_id_none_when_no_meta() {
        let account = Account::default();
        assert_eq!(account.cash_allocation_category_id(), None);
    }

    #[test]
    fn cash_allocation_category_id_with_existing_accounting_meta() {
        let account = Account {
            meta: Some(
                r#"{"accountingSettings":{"costBasisMethod":"fifo"},"allocation":{"cashCategoryId":"EQUITY"}}"#
                    .to_string(),
            ),
            ..Account::default()
        };
        assert_eq!(
            account.cash_allocation_category_id(),
            Some("EQUITY".to_string())
        );
    }

    // ==================== Accounting Settings Tests ====================

    fn accounting_settings_of(meta: Option<&str>) -> crate::Result<AccountAccountingSettings> {
        Account {
            id: "acc".to_string(),
            meta: meta.map(String::from),
            ..Account::default()
        }
        .accounting_settings()
    }

    /// Engine rules R7.2: an account without settings takes the defaults.
    #[test]
    fn absent_accounting_settings_read_as_the_defaults() {
        for meta in [
            None,
            Some(""),
            Some(" \n "),
            Some("{}"),
            Some(r#"{"allocation":{"cashCategoryId":"EQUITY"}}"#),
            Some("[]"),
        ] {
            let settings =
                accounting_settings_of(meta).unwrap_or_else(|error| panic!("{meta:?}: {error}"));
            assert_eq!(
                settings,
                AccountAccountingSettings {
                    created_at: settings.created_at.clone(),
                    updated_at: settings.updated_at.clone(),
                    ..AccountAccountingSettings::default_for_account("acc")
                },
                "{meta:?}"
            );
        }
    }

    /// Engine rules R7.2: settings this version cannot read are an error for
    /// their account, never the defaults.
    #[test]
    fn accounting_settings_this_version_cannot_read_are_an_error() {
        for meta in [
            "{NEWER_CODE",
            r#"{"accounting":"NEWER_CODE"}"#,
            r#"{"accounting":null}"#,
            r#"{"accounting":["NEWER_CODE"]}"#,
            r#"{"accounting":{"costBasisMethod":"NEWER_CODE"}}"#,
            r#"{"accounting":{"costBasisMethod":987654321}}"#,
            r#"{"accounting":{"costBasisProfile":"NEWER_CODE"}}"#,
            r#"{"accounting":{"poolingScope":"NEWER_CODE"}}"#,
            r#"{"accounting":{"lotSelectionStrategy":"NEWER_CODE"}}"#,
            r#"{"accounting":{"createdAt":987654321}}"#,
        ] {
            let error = accounting_settings_of(Some(meta))
                .expect_err(meta)
                .to_string();
            assert!(
                error.contains("Accounting settings for account acc cannot be read"),
                "{meta}: {error}"
            );
            // Failures are logged: the message names what it could not read,
            // never the stored value.
            assert!(
                !error.contains("NEWER_CODE") && !error.contains("987654321"),
                "{meta}: {error}"
            );
        }
    }

    /// Engine rules R7.2: every method the engine computes is a code these
    /// settings store and pass to it, so the form's methods are computed.
    #[test]
    fn every_method_the_engine_computes_is_a_settings_code_it_accepts() {
        for method in wealthfolio_portfolio_engine::model::CostBasisMethod::ALL {
            let code = method.as_str();
            let meta = format!(r#"{{"accounting":{{"costBasisMethod":"{code}"}}}}"#);
            let settings = accounting_settings_of(Some(&meta)).expect(code);
            assert_eq!(settings.cost_basis_method.as_str(), code);
            settings.ensure_supported_for_calculation().expect(code);
        }
    }

    fn account_with_meta(meta: Option<&str>) -> Account {
        Account {
            meta: meta.map(String::from),
            ..Account::default()
        }
    }

    #[test]
    fn portfolio_flags_default_to_included() {
        for meta in [
            None,
            Some(""),
            Some("not json"),
            Some(r#"{"allocation":{"cashCategoryId":"EQUITY"}}"#),
            Some(r#"{"portfolio":{}}"#),
            Some(r#"{"portfolio":{"includeInNetWorth":"no"}}"#),
        ] {
            let account = account_with_meta(meta);
            assert!(account.include_in_net_worth(), "meta: {meta:?}");
            assert!(account.include_in_performance(), "meta: {meta:?}");
        }
    }

    #[test]
    fn portfolio_flags_read_each_flag_independently() {
        let net_worth_off = account_with_meta(Some(
            r#"{"allocation":{"cashCategoryId":"EQUITY"},"portfolio":{"includeInNetWorth":false}}"#,
        ));
        assert!(!net_worth_off.include_in_net_worth());
        assert!(net_worth_off.include_in_performance());
        // Other meta keys keep working next to the flags.
        assert_eq!(
            net_worth_off.cash_allocation_category_id(),
            Some("EQUITY".to_string())
        );

        let performance_off =
            account_with_meta(Some(r#"{"portfolio":{"includeInPerformance":false}}"#));
        assert!(performance_off.include_in_net_worth());
        assert!(!performance_off.include_in_performance());
    }

    #[test]
    fn aggregate_scope_picks_the_flag_for_the_purpose() {
        use crate::accounts::{account_in_aggregate_scope, AccountPurpose};

        let net_worth_off = account_with_meta(Some(r#"{"portfolio":{"includeInNetWorth":false}}"#));
        let performance_off =
            account_with_meta(Some(r#"{"portfolio":{"includeInPerformance":false}}"#));

        for purpose in [AccountPurpose::NetWorth, AccountPurpose::Holdings] {
            assert!(!account_in_aggregate_scope(&net_worth_off, purpose));
            assert!(account_in_aggregate_scope(&performance_off, purpose));
        }
        for purpose in [AccountPurpose::Performance, AccountPurpose::Income] {
            assert!(account_in_aggregate_scope(&net_worth_off, purpose));
            assert!(!account_in_aggregate_scope(&performance_off, purpose));
        }
        // Spending and the like never depend on the flags.
        for purpose in [
            AccountPurpose::Spending,
            AccountPurpose::GoalFunding,
            AccountPurpose::ContributionLimits,
        ] {
            assert!(account_in_aggregate_scope(&net_worth_off, purpose));
            assert!(account_in_aggregate_scope(&performance_off, purpose));
        }
    }

    #[test]
    fn test_credit_card_rejects_holdings_tracking_mode() {
        let account = NewAccount {
            id: None,
            name: "Card".to_string(),
            account_type: "CREDIT_CARD".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: TrackingMode::Holdings,
        };

        let err = account
            .validate()
            .expect_err("credit cards should not support holdings mode");
        assert!(err
            .to_string()
            .contains("Credit card accounts cannot use HOLDINGS tracking mode"));
    }

    #[test]
    fn account_update_group_distinguishes_omitted_null_and_name() {
        let base = serde_json::json!({
            "name": "Brokerage", "accountType": "SECURITIES",
            "isDefault": false, "isActive": true
        });
        let read = |value| {
            serde_json::from_value::<AccountUpdate>(value)
                .unwrap()
                .group
        };
        assert_eq!(read(base.clone()), None);
        let mut with_group = base;
        with_group["group"] = serde_json::Value::Null;
        assert_eq!(read(with_group.clone()), Some(None));
        with_group["group"] = serde_json::json!("Retirement");
        assert_eq!(read(with_group), Some(Some("Retirement".to_string())));
    }

    // ==================== Account Number Tests ====================

    #[test]
    fn account_number_is_trimmed_and_blank_is_none() {
        assert_eq!(
            normalize_account_number("  DE89 3704 0044 0532 0130 00 ").unwrap(),
            Some("DE89 3704 0044 0532 0130 00".to_string())
        );
        assert_eq!(normalize_account_number("   ").unwrap(), None);
        assert_eq!(normalize_account_number("").unwrap(), None);
    }

    #[test]
    fn account_number_longer_than_the_cap_is_rejected() {
        let at_cap = "9".repeat(ACCOUNT_NUMBER_MAX_CHARS);
        assert_eq!(
            normalize_account_number(&format!(" {at_cap} ")).unwrap(),
            Some(at_cap.clone())
        );
        // Characters, not bytes: a multi-byte character counts once.
        assert!(normalize_account_number(&"é".repeat(ACCOUNT_NUMBER_MAX_CHARS)).is_ok());

        let err = normalize_account_number(&format!("{at_cap}9"))
            .expect_err("a number over the cap should be rejected");
        assert!(err.to_string().contains("Account number"));
    }

    // ==================== Helper Functions ====================

    fn create_test_account(tracking_mode: TrackingMode) -> Account {
        Account {
            id: "test-account-id".to_string(),
            name: "Test Account".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode,
        }
    }
}
