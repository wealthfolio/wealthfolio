//! Settings updates on real SQLite: a rejected update, including one with an
//! invalid base currency, changes neither the base currency nor its FX pairs,
//! and one that fails to save keeps the old base currency.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod common;

use std::sync::Arc;

use diesel::prelude::*;
use serde_json::json;
use wealthfolio_core::events::MockDomainEventSink;
use wealthfolio_core::fx::FxService;
use wealthfolio_core::settings::{
    SettingsRepositoryTrait, SettingsService, SettingsServiceTrait, SettingsUpdate,
};
use wealthfolio_storage_sqlite::{
    assets::AssetRepository, db, fx::FxRepository, schema::assets, settings::SettingsRepository,
    DbPool,
};

struct Fixture {
    settings: SettingsService,
    repository: Arc<SettingsRepository>,
    pool: Arc<DbPool>,
    events: MockDomainEventSink,
    _dir: common::TestDir,
}

async fn fixture() -> Fixture {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
        (*pool).clone(),
        Arc::new(|| {}),
        Arc::default(),
    )
    .unwrap();
    let events = MockDomainEventSink::new();
    let fx = FxService::new(Arc::new(FxRepository::new(pool.clone(), writer.clone())))
        .with_event_sink(Arc::new(events.clone()));
    let repository = Arc::new(SettingsRepository::new(pool.clone(), writer.clone()));
    let settings = SettingsService::new(
        repository.clone(),
        Arc::new(fx),
        Arc::new(AssetRepository::new(pool.clone(), writer)),
    );
    // A CAD account needs an FX pair to every new base currency.
    diesel::sql_query("INSERT INTO accounts (id, name, currency) VALUES ('cad', 'CAD', 'CAD')")
        .execute(&mut db::get_connection(&pool).unwrap())
        .unwrap();
    settings
        .update_settings(&update(json!({"baseCurrency": "USD", "timezone": "UTC"})))
        .await
        .unwrap();
    events.clear();
    Fixture {
        settings,
        repository,
        pool,
        events,
        _dir: dir,
    }
}

fn update(value: serde_json::Value) -> SettingsUpdate {
    serde_json::from_value(value).unwrap()
}

fn fx_pairs(pool: &DbPool) -> Vec<Option<String>> {
    assets::table
        .filter(assets::kind.eq("FX"))
        .select(assets::instrument_key)
        .order(assets::instrument_key)
        .load(&mut db::get_connection(pool).unwrap())
        .unwrap()
}

fn assert_unchanged(fixture: &Fixture) {
    let settings = fixture.settings.get_settings().unwrap();
    assert_eq!(settings.base_currency, "USD");
    assert_eq!(settings.timezone, "UTC");
}

#[tokio::test]
async fn rejected_update_keeps_the_base_currency_and_registers_no_fx_pair() {
    let fixture = fixture().await;
    assert_eq!(fx_pairs(&fixture.pool), [Some("FX:CAD/USD".to_string())]);

    let rejected = update(json!({"baseCurrency": "EUR", "timezone": "Mars/Olympus"}));
    assert!(fixture.settings.update_settings(&rejected).await.is_err());

    assert_unchanged(&fixture);
    assert_eq!(fx_pairs(&fixture.pool), [Some("FX:CAD/USD".to_string())]);
    assert!(fixture.events.events().is_empty());

    let accepted = update(json!({"baseCurrency": "EUR", "timezone": "Europe/Paris"}));
    fixture.settings.update_settings(&accepted).await.unwrap();
    let settings = fixture.settings.get_settings().unwrap();
    assert_eq!(settings.base_currency, "EUR");
    assert_eq!(settings.timezone, "Europe/Paris");
    assert_eq!(
        fx_pairs(&fixture.pool),
        [
            Some("FX:CAD/EUR".to_string()),
            Some("FX:CAD/USD".to_string()),
            Some("FX:USD/EUR".to_string())
        ]
    );
}

#[tokio::test]
async fn failed_save_keeps_the_base_currency() {
    let fixture = fixture().await;
    diesel::sql_query(
        "CREATE TRIGGER fail_timezone BEFORE INSERT ON app_settings \
         WHEN NEW.setting_key = 'timezone' BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .execute(&mut db::get_connection(&fixture.pool).unwrap())
    .unwrap();

    let failing = update(json!({"baseCurrency": "EUR", "timezone": "Europe/Paris"}));
    assert!(fixture.settings.update_settings(&failing).await.is_err());

    assert_unchanged(&fixture);
}

#[tokio::test]
async fn invalid_base_currency_is_rejected_before_any_fx_pair_is_registered() {
    let fixture = fixture().await;

    for invalid in ["", "usd", "GBp", "GBX", "USDT", "NOT A CURRENCY"] {
        let rejected = update(json!({"baseCurrency": invalid}));
        assert!(
            fixture.settings.update_settings(&rejected).await.is_err(),
            "{invalid:?} was accepted"
        );
    }

    assert_unchanged(&fixture);
    assert_eq!(fx_pairs(&fixture.pool), [Some("FX:CAD/USD".to_string())]);
    assert!(fixture.events.events().is_empty());
}

#[tokio::test]
async fn saved_invalid_base_currency_is_rejected_when_sent_again() {
    let fixture = fixture().await;
    diesel::sql_query(
        "UPDATE app_settings SET setting_value = 'usd' WHERE setting_key = 'base_currency'",
    )
    .execute(&mut db::get_connection(&fixture.pool).unwrap())
    .unwrap();

    let resent = update(json!({"baseCurrency": "usd", "timezone": "Europe/Paris"}));
    assert!(fixture.settings.update_settings(&resent).await.is_err());

    let settings = fixture.settings.get_settings().unwrap();
    assert_eq!(settings.base_currency, "usd");
    assert_eq!(settings.timezone, "UTC");
}

#[tokio::test]
async fn risk_free_rate_saves_in_percent_and_clears_when_empty() {
    let fixture = fixture().await;
    let saved = || {
        fixture
            .settings
            .get_settings()
            .unwrap()
            .risk_free_rate_percent
    };
    assert_eq!(saved(), None);

    for (sent, stored) in [(" 6.50 ", "6.5"), ("-0.75", "-0.75"), ("1000", "1000")] {
        let accepted = update(json!({"riskFreeRatePercent": sent}));
        fixture.settings.update_settings(&accepted).await.unwrap();
        assert_eq!(saved().as_deref(), Some(stored), "{sent:?}");
    }

    // -100% has no log return, past 1000% is not a rate cash earns, and the
    // field and the Risk panel go to hundredths of a percent.
    for invalid in [
        "six",
        "-100",
        "1000.01",
        "6.5%",
        "6.555",
        "0.0000000001",
        // More digits than a decimal holds: refused, not rounded to 1000 or 0.
        "1000.00000000000000000000000000001",
        "0.00000000000000000000000000001",
    ] {
        let rejected = update(json!({"riskFreeRatePercent": invalid}));
        assert!(
            fixture.settings.update_settings(&rejected).await.is_err(),
            "{invalid:?} was accepted"
        );
    }
    assert_eq!(saved().as_deref(), Some("1000"));

    let cleared = update(json!({"riskFreeRatePercent": ""}));
    fixture.settings.update_settings(&cleared).await.unwrap();
    assert_eq!(saved(), None);
}

#[tokio::test]
async fn risk_free_security_requires_a_base_currency_investment_and_replaces_the_fixed_rate() {
    let fixture = fixture().await;
    diesel::sql_query(
        "INSERT INTO assets (id, kind, quote_mode, quote_ccy) VALUES
         ('proxy', 'INVESTMENT', 'MANUAL', 'USD'),
         ('foreign', 'INVESTMENT', 'MANUAL', 'EUR'),
         ('property', 'PROPERTY', 'MANUAL', 'USD')",
    )
    .execute(&mut db::get_connection(&fixture.pool).unwrap())
    .unwrap();
    let saved = || fixture.settings.get_settings().unwrap();

    fixture
        .settings
        .update_settings(&update(json!({"riskFreeRatePercent": "4"})))
        .await
        .unwrap();
    for rejected in [
        json!({"riskFreeAssetId": "missing"}),
        json!({"riskFreeAssetId": "foreign"}),
        json!({"riskFreeAssetId": "property"}),
        json!({"riskFreeAssetId": "proxy", "riskFreeRatePercent": "4"}),
    ] {
        assert!(fixture
            .settings
            .update_settings(&update(rejected))
            .await
            .is_err());
        assert_eq!(saved().risk_free_asset_id, None);
        assert_eq!(saved().risk_free_rate_percent.as_deref(), Some("4"));
    }

    fixture
        .settings
        .update_settings(&update(json!({"riskFreeAssetId": "proxy"})))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id.as_deref(), Some("proxy"));
    assert_eq!(saved().risk_free_rate_percent, None);
    fixture
        .settings
        .update_settings(&update(json!({"autoUpdateCheckEnabled": false})))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id.as_deref(), Some("proxy"));

    fixture
        .settings
        .update_settings(&update(json!({"riskFreeRatePercent": "0"})))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id, None);
    assert_eq!(saved().risk_free_rate_percent.as_deref(), Some("0"));
    fixture
        .settings
        .update_settings(&update(json!({"riskFreeAssetId": "proxy"})))
        .await
        .unwrap();
    fixture
        .settings
        .update_settings(&update(json!({"riskFreeRatePercent": ""})))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id, None);
    assert_eq!(saved().risk_free_rate_percent, None);

    fixture
        .settings
        .update_settings(&update(json!({"riskFreeAssetId": "proxy"})))
        .await
        .unwrap();
    fixture
        .settings
        .update_settings(&update(json!({"baseCurrency": "EUR"})))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id, None);
    fixture
        .settings
        .update_settings(&update(
            json!({"baseCurrency": "USD", "riskFreeAssetId": "proxy"}),
        ))
        .await
        .unwrap();
    assert_eq!(saved().risk_free_asset_id.as_deref(), Some("proxy"));
}

#[tokio::test]
async fn risk_free_security_uses_the_base_currency_at_commit() {
    let fixture = fixture().await;
    diesel::sql_query(
        "INSERT INTO assets (id, kind, quote_mode, quote_ccy) VALUES
         ('proxy', 'INVESTMENT', 'MANUAL', 'USD'),
         ('foreign', 'INVESTMENT', 'MANUAL', 'EUR')",
    )
    .execute(&mut db::get_connection(&fixture.pool).unwrap())
    .unwrap();
    // Capture the normalized requests a service can queue while the base is USD.
    let select_usd = update(json!({"riskFreeAssetId": "proxy", "riskFreeRatePercent": ""}));
    let save_usd = update(json!({"baseCurrency": "USD"}));
    fixture
        .settings
        .update_settings(&update(json!({
            "baseCurrency": "EUR",
            "riskFreeAssetId": "foreign"
        })))
        .await
        .unwrap();

    assert!(fixture
        .repository
        .update_settings(&select_usd)
        .await
        .is_err());
    assert_eq!(
        fixture
            .settings
            .get_settings()
            .unwrap()
            .risk_free_asset_id
            .as_deref(),
        Some("foreign")
    );
    fixture.repository.update_settings(&save_usd).await.unwrap();
    let saved = fixture.settings.get_settings().unwrap();
    assert_eq!(saved.base_currency, "USD");
    assert_eq!(saved.risk_free_asset_id, None);
}

#[tokio::test]
async fn saved_risk_free_rate_the_ratios_cannot_use_reads_as_none() {
    let fixture = fixture().await;
    fixture
        .settings
        .set_setting_value("risk_free_rate_percent", "-150")
        .await
        .unwrap();

    assert_eq!(
        fixture
            .settings
            .get_settings()
            .unwrap()
            .risk_free_rate_percent,
        None
    );
}

#[tokio::test]
async fn default_return_is_money_weighted_unless_a_method_was_saved() {
    let fixture = fixture().await;
    let settings = fixture.settings;
    assert_eq!(
        settings.get_settings().unwrap().default_return_metric,
        "irr"
    );
    assert_eq!(
        settings
            .get_setting_value("default_return_metric")
            .unwrap()
            .as_deref(),
        Some("irr")
    );
    settings
        .update_settings(&update(json!({"defaultReturnMetric": "twr"})))
        .await
        .unwrap();
    assert_eq!(
        settings.get_settings().unwrap().default_return_metric,
        "twr"
    );
}
