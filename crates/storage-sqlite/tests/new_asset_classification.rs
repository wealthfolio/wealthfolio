//! Classification through direct asset creation and broker batch creation.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod common;

use std::sync::Arc;

use diesel::prelude::*;
use wealthfolio_core::assets::{
    AssetService, AssetServiceTrait, AssetSpec, AutoClassificationService, BrokerInstrumentSubtype,
    ClassificationInput, InstrumentType, NewAsset,
};
use wealthfolio_core::quotes::QuoteService;
use wealthfolio_core::secrets::SecretStore;
use wealthfolio_core::taxonomies::{
    NewAssetTaxonomyAssignment, TaxonomyService, TaxonomyServiceTrait,
};
use wealthfolio_core::Result;
use wealthfolio_storage_sqlite::{
    activities::ActivityRepository,
    assets::AssetRepository,
    db,
    market_data::{MarketDataRepository, QuoteSyncStateRepository},
    taxonomies::TaxonomyRepository,
};

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get_secret(&self, _: &str) -> Result<Option<String>> {
        panic!("Creating an asset must not access credentials")
    }
    fn set_secret(&self, _: &str, _: &str) -> Result<()> {
        panic!("Creating an asset must not access credentials")
    }
    fn delete_secret(&self, _: &str) -> Result<()> {
        panic!("Creating an asset must not access credentials")
    }
}

struct ClassificationTest {
    service: AssetService,
    activities: Arc<ActivityRepository>,
    taxonomies: Arc<dyn TaxonomyServiceTrait>,
    _dir: common::TestDir,
}

async fn setup_classification() -> ClassificationTest {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    diesel::sql_query("UPDATE market_data_providers SET enabled=0")
        .execute(&mut db::get_connection(&pool).unwrap())
        .unwrap();
    let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
        (*pool).clone(),
        Arc::new(|| {}),
        Arc::default(),
    )
    .unwrap();
    let assets = Arc::new(AssetRepository::new(pool.clone(), writer.clone()));
    let market_data = Arc::new(MarketDataRepository::new(pool.clone(), writer.clone()));
    let activities = Arc::new(ActivityRepository::new(pool.clone(), writer.clone()));
    let quotes = QuoteService::new(
        market_data.clone(),
        Arc::new(QuoteSyncStateRepository::new(pool.clone(), writer.clone())),
        market_data,
        assets.clone(),
        activities.clone(),
        Arc::new(NoSecrets),
    )
    .await
    .unwrap();
    let taxonomies: Arc<dyn TaxonomyServiceTrait> = Arc::new(TaxonomyService::new(Arc::new(
        TaxonomyRepository::new(pool.clone(), writer),
    )));
    let service =
        AssetService::with_taxonomy_service(assets, Arc::new(quotes), taxonomies.clone()).unwrap();
    ClassificationTest {
        service,
        activities,
        taxonomies,
        _dir: dir,
    }
}

/// Creates the asset the JSON payload describes and returns its
/// (instrument type, asset class) assignments.
async fn create_and_classify(payload: serde_json::Value) -> (Vec<String>, Vec<String>) {
    let test = setup_classification().await;
    // Both runtimes deserialize the request body into `NewAsset` unchanged.
    let new_asset: NewAsset = serde_json::from_value(payload).unwrap();
    let asset = test.service.create_asset(new_asset).await.unwrap();

    let assignments = test.taxonomies.get_asset_assignments(&asset.id).unwrap();
    let categories = |taxonomy: &str| {
        assignments
            .iter()
            .filter(|a| a.taxonomy_id == taxonomy)
            .map(|a| a.category_id.clone())
            .collect::<Vec<_>>()
    };
    (categories("instrument_type"), categories("asset_classes"))
}

fn broker_spec(symbol: &str, code: &str) -> AssetSpec {
    AssetSpec {
        broker_instrument_subtype: BrokerInstrumentSubtype::from_snaptrade_code(code),
        ..AssetSpec::market_instrument(
            symbol.to_string(),
            symbol.to_string(),
            Some("XNAS".to_string()),
            InstrumentType::Equity,
            "USD".to_string(),
        )
    }
}

#[tokio::test]
async fn newly_synced_broker_subtypes_survive_enrichment_without_implying_exposure() {
    let test = setup_classification().await;
    let cases = [
        ("TSTETF", "et", "ETF"),
        ("TSTCS", "cs", "STOCK_COMMON"),
        ("TSTADR", "ad", "DEPOSITARY_RECEIPT"),
        ("TSTCEF", "cef", "FUND_CLOSED_END"),
        ("TSTPF", "ps", "STOCK_PREFERRED"),
    ];
    let specs = cases
        .iter()
        .map(|(ticker, code, _)| broker_spec(ticker, code))
        .collect();
    let result = test
        .service
        .ensure_assets(specs, test.activities.as_ref())
        .await
        .unwrap();
    assert_eq!(result.created_ids.len(), cases.len());
    let classifier = AutoClassificationService::new(test.taxonomies.clone());

    for (ticker, _, category) in cases {
        let asset_id = &result.input_to_asset_id[&format!("EQUITY:{ticker}@XNAS")];
        let assignments = test.taxonomies.get_asset_assignments(asset_id).unwrap();
        assert_eq!(assignments.len(), 1, "{ticker}");
        assert_eq!(assignments[0].taxonomy_id, "instrument_type", "{ticker}");
        assert_eq!(assignments[0].category_id, category, "{ticker}");
        assert_eq!(assignments[0].source, "BROKER", "{ticker}");
        let assignment_id = &assignments[0].id;

        for quote_type in ["ECNQUOTE", "EQUITY"] {
            classifier
                .classify_asset(
                    asset_id,
                    &ClassificationInput {
                        quote_type: Some(quote_type.to_string()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            let assignments = test.taxonomies.get_asset_assignments(asset_id).unwrap();
            let instrument = assignments
                .iter()
                .find(|assignment| assignment.taxonomy_id == "instrument_type")
                .unwrap();
            assert_eq!(&instrument.id, assignment_id, "{ticker}");
            assert_eq!(instrument.category_id, category, "{ticker}");
            assert_eq!(instrument.source, "BROKER", "{ticker}");
        }
    }
}

#[tokio::test]
async fn broker_sync_keeps_existing_assignments_and_manual_edits() {
    let test = setup_classification().await;
    let initial = test
        .service
        .ensure_assets(
            vec![broker_spec("TSTUNTYPED", ""), broker_spec("TSTETF", "et")],
            test.activities.as_ref(),
        )
        .await
        .unwrap();
    let untyped_id = &initial.input_to_asset_id["EQUITY:TSTUNTYPED@XNAS"];
    let etf_id = &initial.input_to_asset_id["EQUITY:TSTETF@XNAS"];
    let manual = test
        .taxonomies
        .assign_asset_to_category(NewAssetTaxonomyAssignment {
            asset_id: etf_id.clone(),
            taxonomy_id: "instrument_type".to_string(),
            category_id: "ETN".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let resync = test
        .service
        .ensure_assets(
            vec![broker_spec("TSTUNTYPED", "ps"), broker_spec("TSTETF", "et")],
            test.activities.as_ref(),
        )
        .await
        .unwrap();
    assert!(resync.created_ids.is_empty());
    assert!(test
        .taxonomies
        .get_asset_assignments(untyped_id)
        .unwrap()
        .is_empty());

    let classifier = AutoClassificationService::new(test.taxonomies.clone());
    classifier
        .classify_asset(
            etf_id,
            &ClassificationInput {
                quote_type: Some("ETF".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let assignments = test.taxonomies.get_asset_assignments(etf_id).unwrap();
    let instrument = assignments
        .iter()
        .find(|assignment| assignment.taxonomy_id == "instrument_type")
        .unwrap();
    assert_eq!(instrument.id, manual.id);
    assert_eq!(instrument.category_id, "ETN");
    assert_eq!(instrument.source, "manual");
}

fn bond_fund(label: Option<&str>) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "kind": "INVESTMENT",
        "name": "Example Corporate Bond Fund",
        "displayCode": "INFZ00000003",
        "instrumentSymbol": "INFZ00000003",
        "isActive": true,
        "quoteMode": "MANUAL",
        "quoteCcy": "INR",
        "instrumentType": "EQUITY"
    });
    if let Some(label) = label {
        payload["instrumentTypeLabel"] = label.into();
    }
    payload
}

#[tokio::test]
async fn a_new_asset_labelled_as_a_mutual_fund_is_classified_as_one() {
    let (instrument_types, asset_classes) =
        create_and_classify(bond_fund(Some("MUTUALFUND"))).await;

    assert_eq!(instrument_types, ["FUND_MUTUAL"]);
    assert_eq!(asset_classes, ["FIXED_INCOME"]);
}

#[tokio::test]
async fn a_new_asset_without_a_label_is_classified_by_its_instrument_type() {
    let (instrument_types, asset_classes) = create_and_classify(bond_fund(None)).await;

    // A coarse `EQUITY` supports no narrower node in either taxonomy: it could be
    // a common or preferred share, a depositary receipt, or (as here) a fund, so
    // nothing is assumed until a label or a profile says which.
    assert!(instrument_types.is_empty(), "{instrument_types:?}");
    assert!(asset_classes.is_empty(), "{asset_classes:?}");
}

#[tokio::test]
async fn a_label_that_contradicts_the_instrument_type_is_ignored() {
    let mut payload = bond_fund(Some("MUTUALFUND"));
    payload["instrumentType"] = "CRYPTO".into();

    let (instrument_types, asset_classes) = create_and_classify(payload).await;

    // Classified by the instrument type, at the narrowest node it supports.
    assert_eq!(instrument_types, ["DIGITAL_ASSET"]);
    assert_eq!(asset_classes, ["DIGITAL_ASSETS"]);
}

#[tokio::test]
async fn a_label_without_an_instrument_type_still_classifies() {
    let mut payload = bond_fund(Some("MUTUALFUND"));
    payload.as_object_mut().unwrap().remove("instrumentType");

    let (instrument_types, asset_classes) = create_and_classify(payload).await;

    assert_eq!(instrument_types, ["FUND_MUTUAL"]);
    assert_eq!(asset_classes, ["FIXED_INCOME"]);
}
