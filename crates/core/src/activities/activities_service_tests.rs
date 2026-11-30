#[cfg(test)]
pub(crate) mod tests {
    use crate::accounts::{Account, AccountServiceTrait, AccountUpdate, NewAccount};
    use crate::activities::activities_model::*;
    use crate::activities::{
        ActivityCharge, ActivityChargeCategory, ActivityRepositoryTrait, ActivityService,
        ActivityServiceTrait, ImportRun, ImportRunRepositoryTrait, ImportRunStatus,
        TransferLinkState, TransferPairResolution, ACTIVITY_TYPE_ADJUSTMENT, ACTIVITY_TYPE_CREDIT,
        ACTIVITY_TYPE_DEPOSIT, ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT,
        ACTIVITY_TYPE_WITHDRAWAL,
    };
    use crate::assets::{
        canonicalize_market_identity, normalize_quote_ccy_code, parse_crypto_pair_symbol,
        parse_symbol_with_exchange_suffix, resolve_import_quote_ccy_precedence, Asset, AssetKind,
        AssetResolutionInput as ImportAssetResolutionInput, AssetResolutionOutput,
        AssetServiceTrait, InstrumentType, NewAsset, ProviderProfile, QuoteCcyResolutionSource,
        QuoteMode, UpdateAssetProfile,
    };
    use crate::errors::{DatabaseError, Error, Result};
    use crate::events::{DomainEvent, MockDomainEventSink};
    use crate::fx::{ExchangeRate, FxServiceTrait, NewExchangeRate};
    use crate::portfolio::economic_events::BasisStatus;
    use crate::portfolio::valuation::{
        DailyAccountValuation, ExternalFlowSource, ValuationRepositoryTrait, ValuationStatus,
    };
    use crate::quotes::service::ProviderInfo;
    use crate::quotes::{
        LatestQuotePair, LatestQuoteSnapshot, Quote, QuoteImport, QuoteServiceTrait,
        QuoteSyncState, ResolvedQuote, SymbolSearchResult, SymbolSyncPlan, SyncMode, SyncResult,
    };
    use crate::test_support::in_memory::InMemoryValuationRepository;
    use async_trait::async_trait;
    use chrono::{DateTime, NaiveDate, Utc};
    use rust_decimal::Decimal;
    use rust_decimal_macros::dec;
    use serde_json::json;
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};

    // --- Mock AccountService ---
    #[derive(Clone)]
    struct MockAccountService {
        accounts: Arc<Mutex<Vec<Account>>>,
    }

    impl MockAccountService {
        fn new() -> Self {
            Self {
                accounts: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn add_account(&self, account: Account) {
            self.accounts.lock().unwrap().push(account);
        }
    }

    #[async_trait]
    impl AccountServiceTrait for MockAccountService {
        async fn create_account(&self, _new_account: NewAccount) -> Result<Account> {
            unimplemented!()
        }

        async fn update_account(&self, _account_update: AccountUpdate) -> Result<Account> {
            unimplemented!()
        }

        async fn delete_account(&self, _account_id: &str) -> Result<()> {
            unimplemented!()
        }

        fn get_account(&self, account_id: &str) -> Result<Account> {
            let accounts = self.accounts.lock().unwrap();
            accounts
                .iter()
                .find(|a| a.id == account_id)
                .cloned()
                .ok_or_else(|| crate::errors::Error::Unexpected("Account not found".to_string()))
        }

        fn list_accounts(
            &self,
            _active_only: Option<bool>,
            _is_archived_filter: Option<bool>,
            _account_ids: Option<&[String]>,
        ) -> Result<Vec<Account>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn get_all_accounts(&self) -> Result<Vec<Account>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn get_active_accounts(&self) -> Result<Vec<Account>> {
            Ok(self.accounts.lock().unwrap().clone())
        }

        fn get_accounts_by_ids(&self, account_ids: &[String]) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| account_ids.contains(&account.id))
                .cloned()
                .collect())
        }

        fn get_non_archived_accounts(&self) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| !account.is_archived)
                .cloned()
                .collect())
        }

        fn get_active_non_archived_accounts(&self) -> Result<Vec<Account>> {
            Ok(self
                .accounts
                .lock()
                .unwrap()
                .iter()
                .filter(|account| account.is_active && !account.is_archived)
                .cloned()
                .collect())
        }

        fn get_base_currency(&self) -> Option<String> {
            Some("USD".to_string())
        }
    }

    // --- Mock AssetService ---
    #[derive(Clone)]
    struct MockAssetService {
        assets: Arc<Mutex<Vec<Asset>>>,
        get_asset_by_id_error: Arc<Mutex<Option<String>>>,
        get_assets_error: Arc<Mutex<Option<String>>>,
        resolve_import_asset_input_batches: Arc<Mutex<Vec<Vec<ImportAssetResolutionInput>>>>,
        ensure_asset_input_batches: Arc<Mutex<Vec<Vec<crate::assets::AssetSpec>>>>,
    }

    impl MockAssetService {
        fn new() -> Self {
            Self {
                assets: Arc::new(Mutex::new(Vec::new())),
                get_asset_by_id_error: Arc::new(Mutex::new(None)),
                get_assets_error: Arc::new(Mutex::new(None)),
                resolve_import_asset_input_batches: Arc::new(Mutex::new(Vec::new())),
                ensure_asset_input_batches: Arc::new(Mutex::new(Vec::new())),
            }
        }

        fn add_asset(&self, asset: Asset) {
            self.assets.lock().unwrap().push(asset);
        }

        fn set_get_asset_by_id_error(&self, message: &str) {
            *self.get_asset_by_id_error.lock().unwrap() = Some(message.to_string());
        }

        fn resolve_import_asset_call_count(&self) -> usize {
            self.resolve_import_asset_input_batches
                .lock()
                .unwrap()
                .len()
        }
    }

    #[async_trait]
    impl AssetServiceTrait for MockAssetService {
        fn get_assets(&self) -> Result<Vec<Asset>> {
            if let Some(message) = self.get_assets_error.lock().unwrap().clone() {
                return Err(Error::Unexpected(message));
            }
            Ok(self.assets.lock().unwrap().clone())
        }

        fn get_asset_by_id(&self, asset_id: &str) -> Result<Asset> {
            if let Some(message) = self.get_asset_by_id_error.lock().unwrap().clone() {
                return Err(Error::Unexpected(message));
            }
            let assets = self.assets.lock().unwrap();
            assets
                .iter()
                .find(|a| a.id == asset_id)
                .cloned()
                .ok_or_else(|| {
                    Error::Database(DatabaseError::NotFound(format!(
                        "Asset not found: {asset_id}",
                    )))
                })
        }

        async fn delete_asset(&self, _asset_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn update_asset_profile(
            &self,
            _asset_id: &str,
            _payload: UpdateAssetProfile,
        ) -> Result<Asset> {
            unimplemented!()
        }

        async fn update_quote_mode(&self, _asset_id: &str, _quote_mode: &str) -> Result<Asset> {
            // Return a dummy asset
            Ok(Asset::default())
        }

        async fn get_assets_by_asset_ids(&self, _asset_ids: &[String]) -> Result<Vec<Asset>> {
            unimplemented!()
        }

        async fn create_asset(&self, _new_asset: crate::assets::NewAsset) -> Result<Asset> {
            unimplemented!()
        }

        async fn get_or_create_minimal_asset(
            &self,
            asset_id: &str,
            context_currency: Option<String>,
            metadata: Option<crate::assets::AssetMetadata>,
            _quote_mode: Option<String>,
        ) -> Result<Asset> {
            if let Ok(existing) = self.get_asset_by_id(asset_id) {
                return Ok(existing);
            }
            // Mirror the real service: a missing asset is created minimally,
            // with the kind the activity resolved.
            let requested_quote_ccy = metadata.as_ref().and_then(|metadata| {
                normalize_quote_ccy_code(metadata.requested_quote_ccy.as_deref())
            });
            let mut created = create_test_asset(
                asset_id,
                requested_quote_ccy
                    .as_deref()
                    .or(context_currency.as_deref())
                    .unwrap_or("USD"),
            );
            if let Some(metadata) = metadata {
                if let Some(kind) = metadata.kind {
                    created.kind = kind;
                }
                let canonical = canonicalize_market_identity(
                    metadata.instrument_type.clone(),
                    metadata
                        .instrument_symbol
                        .as_deref()
                        .or(metadata.display_code.as_deref()),
                    metadata.instrument_exchange_mic.as_deref(),
                    Some(&created.quote_ccy),
                );
                created.instrument_type = metadata.instrument_type;
                created.instrument_symbol = canonical.instrument_symbol;
                created.instrument_exchange_mic = canonical
                    .instrument_exchange_mic
                    .or(metadata.instrument_exchange_mic);
                created.display_code = canonical.display_code.or(metadata.display_code);
                created.quote_ccy = canonical.quote_ccy.unwrap_or(created.quote_ccy);
                created.metadata = metadata.asset_metadata;
            }
            self.assets.lock().unwrap().push(created.clone());
            Ok(created)
        }

        async fn enrich_asset_profile(&self, _asset_id: &str) -> Result<Asset> {
            unimplemented!()
        }

        async fn enrich_assets(&self, _asset_ids: Vec<String>) -> Result<(usize, usize, usize)> {
            Ok((0, 0, 0))
        }

        async fn cleanup_legacy_metadata(&self, _asset_id: &str) -> Result<()> {
            Ok(())
        }

        async fn merge_unknown_asset(
            &self,
            _resolved_asset_id: &str,
            _unknown_asset_id: &str,
            _activity_repository: &dyn crate::activities::ActivityRepositoryTrait,
        ) -> Result<u32> {
            Ok(0)
        }

        async fn ensure_assets(
            &self,
            mut specs: Vec<crate::assets::AssetSpec>,
            _activity_repository: &dyn crate::activities::ActivityRepositoryTrait,
        ) -> Result<crate::assets::EnsureAssetsResult> {
            self.ensure_asset_input_batches
                .lock()
                .unwrap()
                .push(specs.clone());
            let mut result = crate::assets::EnsureAssetsResult::default();
            let mut assets = self.assets.lock().unwrap();

            let input_keys: Vec<Option<String>> = specs
                .iter()
                .map(|spec| spec.id.clone().or_else(|| spec.instrument_key()))
                .collect();
            let resolutions = crate::assets::resolve_bond_aliases(&specs, &assets);
            for (spec, resolution) in specs.iter_mut().zip(resolutions) {
                resolution.apply_to_spec(spec);
            }

            for (spec, input_key) in specs.into_iter().zip(input_keys) {
                if let Some(ref id) = spec.id {
                    // Look up existing assets by spec ID
                    if let Some(asset) = assets.iter().find(|a| a.id == *id) {
                        result.assets.insert(id.clone(), asset.clone());
                        if let Some(input_key) = input_key {
                            result.input_to_asset_id.insert(input_key, id.clone());
                        }
                    }
                    continue;
                }
                // Natural-identity spec: create the asset, mirroring the real
                // service, so symbol-only import rows resolve in tests.
                let instrument_key = spec.instrument_key();
                if let Some(existing) = assets
                    .iter()
                    .find(|a| a.instrument_key.is_some() && a.instrument_key == instrument_key)
                {
                    result.assets.insert(existing.id.clone(), existing.clone());
                    if let Some(input_key) = input_key {
                        result
                            .input_to_asset_id
                            .insert(input_key, existing.id.clone());
                    }
                    continue;
                }
                let symbol = spec
                    .display_code
                    .clone()
                    .or_else(|| spec.instrument_symbol.clone())
                    .unwrap_or_else(|| "CREATED".to_string());
                // Preserve existing test IDs; distinct assets still need unique IDs.
                let mut id = format!("created-{}", symbol);
                if assets.iter().any(|asset| asset.id == id) {
                    id = uuid::Uuid::new_v4().to_string();
                }
                let created = Asset {
                    id,
                    display_code: Some(symbol.clone()),
                    instrument_symbol: spec.instrument_symbol.clone(),
                    instrument_exchange_mic: spec.instrument_exchange_mic.clone(),
                    quote_ccy: spec.quote_ccy.clone(),
                    kind: spec.kind,
                    instrument_type: spec.instrument_type,
                    instrument_key,
                    metadata: spec.metadata,
                    ..Default::default()
                };
                result.created_ids.push(created.id.clone());
                result.assets.insert(created.id.clone(), created.clone());
                if let Some(input_key) = input_key {
                    result
                        .input_to_asset_id
                        .insert(input_key, created.id.clone());
                }
                assets.push(created);
            }

            Ok(result)
        }

        async fn resolve_import_asset_inputs(
            &self,
            inputs: Vec<ImportAssetResolutionInput>,
        ) -> Result<Vec<AssetResolutionOutput>> {
            self.resolve_import_asset_input_batches
                .lock()
                .unwrap()
                .push(inputs.clone());
            let assets = self.assets.lock().unwrap().clone();

            Ok(inputs
                .into_iter()
                .map(|input| {
                    let source_symbol = input.source_symbol.trim().to_string();
                    let (base_symbol, suffix_mic) =
                        parse_symbol_with_exchange_suffix(&source_symbol);
                    let mut exchange_mic = input
                        .exchange_mic
                        .clone()
                        .or_else(|| suffix_mic.map(str::to_string));
                    let provider_resolution = if source_symbol.eq_ignore_ascii_case("BRK.B") {
                        Some((
                            "BRK.B".to_string(),
                            "XNYS".to_string(),
                            "USD".to_string(),
                            "Berkshire Hathaway Inc.".to_string(),
                            "BRK-B".to_string(),
                        ))
                    } else if source_symbol.eq_ignore_ascii_case("OAA1") {
                        // The only listings a search finds are German ones of an
                        // unrelated company, as Yahoo returns for this ticker.
                        Some((
                            "OAA1".to_string(),
                            "XSTU".to_string(),
                            "EUR".to_string(),
                            "Power Metals Corp.".to_string(),
                            "OAA1.SG".to_string(),
                        ))
                    } else if source_symbol.eq_ignore_ascii_case("VOD.L") {
                        Some((
                            "VOD".to_string(),
                            "XLON".to_string(),
                            "GBp".to_string(),
                            "Vodafone Group Public Limited Company".to_string(),
                            "VOD.L".to_string(),
                        ))
                    } else {
                        None
                    };
                    if exchange_mic.is_none() {
                        exchange_mic = provider_resolution
                            .as_ref()
                            .map(|(_, mic, _, _, _)| mic.clone());
                    }
                    // AMFI's scheme 120505 resolves as the real resolver does: no
                    // exchange, and identified by AMFI's own scheme code.
                    let provider_id = if source_symbol == "120505" {
                        Some("AMFI".to_string())
                    } else {
                        provider_resolution.as_ref().map(|_| "YAHOO".to_string())
                    };
                    let provider_symbol = if source_symbol == "120505" {
                        Some(source_symbol.clone())
                    } else {
                        provider_resolution
                            .as_ref()
                            .map(|(_, _, _, _, symbol)| symbol.clone())
                    };

                    let mut instrument_type = input.instrument_type.clone().or_else(|| {
                        if parse_crypto_pair_symbol(base_symbol).is_some()
                            || matches!(base_symbol.to_uppercase().as_str(), "BTC" | "ETH")
                        {
                            Some(InstrumentType::Crypto)
                        } else if crate::utils::occ_symbol::looks_like_occ_symbol(base_symbol) {
                            Some(InstrumentType::Option)
                        } else {
                            Some(InstrumentType::Equity)
                        }
                    });
                    if matches!(
                        instrument_type.as_ref(),
                        Some(InstrumentType::Crypto | InstrumentType::Fx)
                    ) {
                        exchange_mic = None;
                    }

                    let mut canonical_symbol = match instrument_type.as_ref() {
                        Some(InstrumentType::Crypto) => parse_crypto_pair_symbol(base_symbol)
                            .map(|(base, _)| base)
                            .unwrap_or_else(|| base_symbol.to_string()),
                        Some(InstrumentType::Option) => {
                            crate::utils::occ_symbol::normalize_option_symbol(base_symbol)
                                .unwrap_or_else(|| base_symbol.to_string())
                        }
                        _ => provider_resolution
                            .as_ref()
                            .map(|(symbol, _, _, _, _)| symbol.clone())
                            .unwrap_or_else(|| base_symbol.to_string()),
                    };

                    let pair_quote = if instrument_type.as_ref() == Some(&InstrumentType::Crypto) {
                        parse_crypto_pair_symbol(base_symbol).map(|(_, quote)| quote)
                    } else {
                        None
                    };

                    let existing_asset = input
                        .asset_id
                        .as_deref()
                        .and_then(|id| assets.iter().find(|asset| asset.id == id))
                        .or_else(|| {
                            input.isin.as_deref().and_then(|isin| {
                                let normalized = isin.trim().to_uppercase();
                                assets.iter().find(|asset| {
                                    asset
                                        .metadata
                                        .as_ref()
                                        .and_then(|metadata| metadata.get("identifiers"))
                                        .and_then(|ids| ids.get("isin"))
                                        .and_then(|value| value.as_str())
                                        .is_some_and(|asset_isin| {
                                            asset_isin.eq_ignore_ascii_case(&normalized)
                                        })
                                })
                            })
                        })
                        .or_else(|| {
                            assets.iter().find(|asset| {
                                asset.instrument_symbol.as_deref().is_some_and(|symbol| {
                                    symbol.eq_ignore_ascii_case(&canonical_symbol)
                                }) && instrument_type.as_ref().is_none_or(|itype| {
                                    asset.instrument_type.as_ref() == Some(itype)
                                }) && match instrument_type.as_ref() {
                                    Some(InstrumentType::Crypto | InstrumentType::Fx) => input
                                        .quote_ccy
                                        .as_deref()
                                        .or(pair_quote.as_deref())
                                        .is_none_or(|quote| {
                                            asset.quote_ccy.eq_ignore_ascii_case(quote)
                                        }),
                                    _ => match (
                                        exchange_mic.as_deref(),
                                        asset.instrument_exchange_mic.as_deref(),
                                    ) {
                                        (Some(expected), Some(actual)) => {
                                            actual.eq_ignore_ascii_case(expected)
                                        }
                                        (Some(_), _) => false,
                                        (None, _) => true,
                                    },
                                }
                            })
                        });

                    if let Some(asset) = existing_asset {
                        if let Some(symbol) = asset
                            .instrument_symbol
                            .as_deref()
                            .map(str::trim)
                            .filter(|symbol| !symbol.is_empty())
                        {
                            canonical_symbol = symbol.to_string();
                        }
                        if exchange_mic.is_none() {
                            exchange_mic = asset.instrument_exchange_mic.clone();
                        }
                        if instrument_type.is_none() {
                            instrument_type = asset.instrument_type.clone();
                        }
                    }

                    let explicit_quote_ccy = normalize_quote_ccy_code(input.quote_ccy.as_deref());
                    let existing_quote_ccy = existing_asset.map(|asset| asset.quote_ccy.clone());
                    let provider_quote_ccy = provider_resolution
                        .as_ref()
                        .map(|(_, _, quote, _, _)| quote.clone());
                    let mic_quote_ccy = exchange_mic
                        .as_deref()
                        .and_then(wealthfolio_market_data::mic_to_currency)
                        .map(str::to_string);
                    // As in the real resolver, the activity's currency names the
                    // listing only when the row also names a venue.
                    let has_market_hint = input.exchange_mic.is_some() || suffix_mic.is_some();
                    let activity_quote_ccy = input
                        .activity_currency
                        .clone()
                        .filter(|currency| has_market_hint && !currency.trim().is_empty());
                    // The last resort is still the activity's currency.
                    let terminal_currency = input
                        .activity_currency
                        .clone()
                        .filter(|currency| !currency.trim().is_empty())
                        .unwrap_or_else(|| input.account_currency.clone());
                    let (quote_ccy, quote_ccy_source) = resolve_import_quote_ccy_precedence(
                        explicit_quote_ccy.as_deref().or(pair_quote.as_deref()),
                        existing_quote_ccy.as_deref(),
                        activity_quote_ccy.as_deref(),
                        provider_quote_ccy.as_deref(),
                        mic_quote_ccy.as_deref(),
                        Some(terminal_currency.as_str()),
                    )
                    .unwrap_or_else(|| {
                        (
                            terminal_currency.clone(),
                            QuoteCcyResolutionSource::TerminalFallback,
                        )
                    });
                    let kind = match instrument_type.as_ref() {
                        Some(InstrumentType::Fx) => AssetKind::Fx,
                        _ => AssetKind::Investment,
                    };
                    let quote_mode = input.quote_mode.unwrap_or(QuoteMode::Market);
                    let existing_asset_id = existing_asset.map(|asset| asset.id.clone());
                    let name = existing_asset
                        .and_then(|asset| asset.name.clone())
                        .or_else(|| {
                            provider_resolution
                                .as_ref()
                                .map(|(_, _, _, name, _)| name.clone())
                        })
                        .or_else(|| Some(canonical_symbol.clone()));
                    let review_symbol = if instrument_type.as_ref() == Some(&InstrumentType::Equity)
                    {
                        exchange_mic
                            .as_deref()
                            .and_then(|mic| match mic.to_uppercase().as_str() {
                                "XETR" => Some(".DE"),
                                "XTSE" => Some(".TO"),
                                "XLON" => Some(".L"),
                                "BCXE" => Some(".XC"),
                                _ => None,
                            })
                            .filter(|suffix| !suffix.is_empty())
                            .map(|suffix| format!("{canonical_symbol}{suffix}"))
                            .or_else(|| Some(canonical_symbol.clone()))
                    } else {
                        Some(canonical_symbol.clone())
                    };
                    let draft = existing_asset_id.is_none().then(|| NewAsset {
                        id: None,
                        kind: kind.clone(),
                        name: name.clone(),
                        display_code: Some(canonical_symbol.clone()),
                        is_active: true,
                        quote_mode,
                        quote_ccy: quote_ccy.clone(),
                        instrument_type: instrument_type.clone(),
                        instrument_type_label: None,
                        instrument_symbol: Some(canonical_symbol.clone()),
                        instrument_exchange_mic: exchange_mic.clone(),
                        provider_config: None,
                        provider_id: provider_id.clone(),
                        provider_symbol: provider_symbol.clone(),
                        notes: None,
                        metadata: None,
                    });

                    let resolves_without_exchange =
                        source_symbol == "120505" && existing_asset_id.is_none();
                    AssetResolutionOutput {
                        key: input.key,
                        source_symbol,
                        canonical_symbol: Some(canonical_symbol),
                        exchange_mic,
                        quote_ccy: Some(quote_ccy),
                        quote_ccy_source: Some(quote_ccy_source),
                        instrument_type,
                        kind: Some(kind),
                        provider_id: provider_id.clone(),
                        provider_symbol: provider_symbol.clone(),
                        provider_config: None,
                        review_symbol,
                        resolves_without_exchange,
                        existing_asset_id,
                        name,
                        draft,
                    }
                })
                .collect())
        }
    }

    // --- Mock FxService ---
    #[derive(Clone, Default)]
    struct MockFxService {
        registered_pairs: Arc<Mutex<HashSet<(String, String)>>>,
    }

    impl MockFxService {
        fn new() -> Self {
            Self {
                registered_pairs: Arc::new(Mutex::new(HashSet::new())),
            }
        }

        fn get_registered_pairs(&self) -> HashSet<(String, String)> {
            self.registered_pairs.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl FxServiceTrait for MockFxService {
        fn initialize(&self) -> Result<()> {
            Ok(())
        }

        async fn add_exchange_rate(&self, _new_rate: NewExchangeRate) -> Result<ExchangeRate> {
            unimplemented!()
        }

        fn get_historical_rates(
            &self,
            _from_currency: &str,
            _to_currency: &str,
            _days: i64,
        ) -> Result<Vec<ExchangeRate>> {
            unimplemented!()
        }

        async fn update_exchange_rate(
            &self,
            _from_currency: &str,
            _to_currency: &str,
            _rate: Decimal,
        ) -> Result<ExchangeRate> {
            unimplemented!()
        }

        fn get_latest_exchange_rate(
            &self,
            _from_currency: &str,
            _to_currency: &str,
        ) -> Result<Decimal> {
            Ok(Decimal::ONE)
        }

        fn get_exchange_rate_for_date(
            &self,
            _from_currency: &str,
            _to_currency: &str,
            _date: NaiveDate,
        ) -> Result<Decimal> {
            Ok(Decimal::ONE)
        }

        fn convert_currency(
            &self,
            amount: Decimal,
            _from_currency: &str,
            _to_currency: &str,
        ) -> Result<Decimal> {
            Ok(amount)
        }

        fn convert_currency_for_date(
            &self,
            amount: Decimal,
            _from_currency: &str,
            _to_currency: &str,
            _date: NaiveDate,
        ) -> Result<Decimal> {
            Ok(amount)
        }

        fn get_latest_exchange_rates(&self) -> Result<Vec<ExchangeRate>> {
            unimplemented!()
        }

        async fn delete_exchange_rate(&self, _rate_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn register_currency_pair(
            &self,
            from_currency: &str,
            to_currency: &str,
        ) -> Result<()> {
            let mut pairs = self.registered_pairs.lock().unwrap();
            pairs.insert((from_currency.to_string(), to_currency.to_string()));
            Ok(())
        }

        async fn register_currency_pair_manual(
            &self,
            _from_currency: &str,
            _to_currency: &str,
        ) -> Result<()> {
            unimplemented!()
        }

        async fn ensure_fx_pairs(&self, pairs: Vec<(String, String)>) -> Result<()> {
            let mut registered = self.registered_pairs.lock().unwrap();
            for (from, to) in pairs {
                registered.insert((from, to));
            }
            Ok(())
        }
    }

    // --- Mock QuoteService ---
    #[derive(Clone, Default)]
    struct MockQuoteService;

    #[async_trait]
    impl QuoteServiceTrait for MockQuoteService {
        fn get_latest_quote(&self, _symbol: &str) -> Result<Quote> {
            unimplemented!()
        }

        fn get_latest_quotes(&self, _symbols: &[String]) -> Result<HashMap<String, Quote>> {
            unimplemented!()
        }

        fn get_latest_quotes_as_of(
            &self,
            _symbols: &[String],
            _as_of: chrono::NaiveDate,
        ) -> Result<HashMap<String, Quote>> {
            Ok(HashMap::new())
        }

        fn get_sparse_asset_market_facts(
            &self,
            _requests: &[(String, NaiveDate)],
        ) -> Result<crate::quotes::SparseAssetMarketFacts> {
            Ok(crate::quotes::SparseAssetMarketFacts::default())
        }

        fn get_latest_quotes_snapshot(
            &self,
            asset_ids: &[String],
        ) -> Result<HashMap<String, LatestQuoteSnapshot>> {
            let today = Utc::now().date_naive();
            let quotes = self.get_latest_quotes(asset_ids)?;
            Ok(quotes
                .into_iter()
                .map(|(asset_id, quote)| {
                    let quote_day = quote.timestamp.date_naive();
                    (
                        asset_id,
                        LatestQuoteSnapshot {
                            quote: Some(quote),
                            is_stale: quote_day < today,
                            effective_market_date: today.to_string(),
                            quote_date: Some(quote_day.to_string()),
                            no_quote_reason: None,
                        },
                    )
                })
                .collect())
        }

        fn get_latest_quotes_pair(
            &self,
            _symbols: &[String],
        ) -> Result<HashMap<String, LatestQuotePair>> {
            unimplemented!()
        }

        fn get_historical_quotes(&self, _symbol: &str) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        fn get_all_historical_quotes(&self) -> Result<HashMap<String, Vec<(NaiveDate, Quote)>>> {
            unimplemented!()
        }

        fn get_quotes_in_range(
            &self,
            _symbols: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        fn get_sparse_quotes_in_range(
            &self,
            symbols: &HashSet<String>,
            start: NaiveDate,
            end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            if !symbols.contains("PARITY_ASSET") {
                return Ok(Vec::new());
            }
            Ok([
                ("2026-06-01", dec!(100)),
                ("2026-06-03", dec!(102)),
                ("2026-06-05", dec!(52)),
            ]
            .into_iter()
            .filter_map(|(date, close)| {
                let quote_date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
                (quote_date >= start && quote_date <= end).then(|| Quote {
                    id: format!("PARITY_ASSET-{date}"),
                    asset_id: "PARITY_ASSET".to_string(),
                    timestamp: quote_date.and_hms_opt(12, 0, 0).unwrap().and_utc(),
                    open: close,
                    high: close,
                    low: close,
                    close,
                    adjclose: close,
                    volume: Decimal::ZERO,
                    currency: "USD".to_string(),
                    data_source: "TEST".to_string(),
                    created_at: quote_date.and_hms_opt(12, 0, 0).unwrap().and_utc(),
                    notes: None,
                })
            })
            .collect())
        }

        fn get_quotes_in_range_filled(
            &self,
            _symbols: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn get_daily_quotes(
            &self,
            _asset_ids: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<HashMap<NaiveDate, HashMap<String, Quote>>> {
            unimplemented!()
        }

        async fn add_quote(&self, _quote: &Quote) -> Result<Quote> {
            unimplemented!()
        }

        async fn update_quote(&self, quote: Quote) -> Result<Quote> {
            Ok(quote)
        }

        async fn delete_quote(&self, _quote_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn bulk_upsert_quotes(&self, _quotes: Vec<Quote>) -> Result<usize> {
            unimplemented!()
        }

        async fn search_symbol(&self, _query: &str) -> Result<Vec<SymbolSearchResult>> {
            unimplemented!()
        }

        async fn search_symbol_with_currency(
            &self,
            query: &str,
            _account_currency: Option<&str>,
        ) -> Result<Vec<SymbolSearchResult>> {
            if query.eq_ignore_ascii_case("VWRPL") {
                return Ok(vec![SymbolSearchResult {
                    symbol: "VWRPL".to_string(),
                    short_name: "Vanguard FTSE All-World".to_string(),
                    long_name: "Vanguard FTSE All-World UCITS ETF".to_string(),
                    exchange: "LSE".to_string(),
                    exchange_mic: Some("XLON".to_string()),
                    exchange_name: Some("London Stock Exchange".to_string()),
                    quote_type: "EQUITY".to_string(),
                    type_display: "ETF".to_string(),
                    currency: Some("GBP".to_string()),
                    currency_source: Some("provider".to_string()),
                    data_source: Some("YAHOO".to_string()),
                    is_existing: false,
                    existing_asset_id: None,
                    index: String::new(),
                    score: 1.0,
                    ..Default::default()
                }]);
            }

            if query.eq_ignore_ascii_case("MSF.DE") {
                return Ok(vec![SymbolSearchResult {
                    symbol: "MSF".to_string(),
                    short_name: "Microsoft Corporation".to_string(),
                    long_name: "Microsoft Corporation".to_string(),
                    exchange: "NMS".to_string(),
                    exchange_mic: Some("XNAS".to_string()),
                    exchange_name: Some("NASDAQ".to_string()),
                    quote_type: "EQUITY".to_string(),
                    type_display: "Equity".to_string(),
                    currency: Some("USD".to_string()),
                    currency_source: Some("provider".to_string()),
                    data_source: Some("YAHOO".to_string()),
                    is_existing: false,
                    existing_asset_id: None,
                    index: String::new(),
                    score: 1.0,
                    ..Default::default()
                }]);
            }

            if query.eq_ignore_ascii_case("BRK.B") {
                return Ok(vec![SymbolSearchResult {
                    symbol: "BRK.B".to_string(),
                    short_name: "Berkshire Hathaway Inc.".to_string(),
                    long_name: "Berkshire Hathaway Inc.".to_string(),
                    exchange: "NYQ".to_string(),
                    exchange_mic: Some("XNYS".to_string()),
                    exchange_name: Some("NYSE".to_string()),
                    quote_type: "EQUITY".to_string(),
                    type_display: "Equity".to_string(),
                    currency: Some("USD".to_string()),
                    currency_source: Some("provider".to_string()),
                    data_source: Some("YAHOO".to_string()),
                    is_existing: false,
                    existing_asset_id: None,
                    index: String::new(),
                    score: 1.0,
                    ..Default::default()
                }]);
            }

            Ok(vec![])
        }

        async fn resolve_symbol_quote(
            &self,
            symbol: &str,
            exchange_mic: Option<&str>,
            _instrument_type: Option<&InstrumentType>,
            _quote_ccy: Option<&str>,
            _preferred_provider: Option<&str>,
            _provider_symbol: Option<&str>,
        ) -> Result<ResolvedQuote> {
            let is_uk_vwrp = (exchange_mic == Some("XLON") || exchange_mic == Some("BCXE"))
                && (symbol.eq_ignore_ascii_case("VWRPL")
                    || symbol.eq_ignore_ascii_case("VWRPL.XC"));
            if is_uk_vwrp {
                return Ok(ResolvedQuote {
                    currency: Some("GBP".to_string()),
                    price: Some(dec!(131.60)),
                    resolved_provider_id: Some("YAHOO".to_string()),
                });
            }

            Ok(ResolvedQuote::default())
        }

        async fn get_asset_profile(&self, _asset: &Asset) -> Result<ProviderProfile> {
            unimplemented!()
        }

        async fn fetch_quotes_from_provider(
            &self,
            _asset_id: &str,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn fetch_quotes_for_symbol(
            &self,
            _symbol: &str,
            _currency: &str,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn sync(
            &self,
            _mode: SyncMode,
            _asset_ids: Option<Vec<String>>,
        ) -> Result<SyncResult> {
            unimplemented!()
        }

        async fn resync(&self, _asset_ids: Option<Vec<String>>) -> Result<SyncResult> {
            unimplemented!()
        }

        async fn refresh_sync_state(&self) -> Result<()> {
            unimplemented!()
        }

        fn get_sync_plan(&self) -> Result<Vec<SymbolSyncPlan>> {
            unimplemented!()
        }

        async fn handle_activity_created(
            &self,
            _symbol: &str,
            _activity_date: NaiveDate,
        ) -> Result<()> {
            Ok(())
        }

        async fn handle_activity_deleted(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        async fn delete_sync_state(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        fn get_symbols_needing_sync(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        fn get_sync_state(&self, _symbol: &str) -> Result<Option<QuoteSyncState>> {
            Ok(None)
        }

        async fn mark_profile_enriched(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        async fn update_position_status_from_holdings(
            &self,
            _current_holdings: &HashMap<String, Decimal>,
        ) -> Result<()> {
            Ok(())
        }

        fn get_sync_states_with_errors(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        async fn reset_sync_errors(&self, _asset_ids: &[String]) -> Result<()> {
            Ok(())
        }

        async fn reset_sync_state_for_profile_change(&self, _asset_id: &str) -> Result<()> {
            Ok(())
        }

        async fn get_providers_info(&self) -> Result<Vec<ProviderInfo>> {
            Ok(vec![])
        }

        async fn update_provider_settings(
            &self,
            _provider_id: &str,
            _priority: i32,
            _enabled: bool,
        ) -> Result<()> {
            Ok(())
        }

        async fn check_quotes_import(
            &self,
            _content: &[u8],
            _has_header_row: bool,
        ) -> Result<Vec<QuoteImport>> {
            Ok(vec![])
        }

        async fn import_quotes(
            &self,
            quotes: Vec<QuoteImport>,
            _overwrite: bool,
        ) -> Result<Vec<QuoteImport>> {
            Ok(quotes)
        }
    }

    #[derive(Clone, Default)]
    struct RecordingQuoteService {
        updated_quotes: Arc<Mutex<Vec<Quote>>>,
    }

    impl RecordingQuoteService {
        fn updated_quotes(&self) -> Vec<Quote> {
            self.updated_quotes.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl QuoteServiceTrait for RecordingQuoteService {
        fn get_latest_quote(&self, _symbol: &str) -> Result<Quote> {
            unimplemented!()
        }

        fn get_latest_quotes(&self, _symbols: &[String]) -> Result<HashMap<String, Quote>> {
            unimplemented!()
        }

        fn get_latest_quotes_as_of(
            &self,
            _symbols: &[String],
            _as_of: chrono::NaiveDate,
        ) -> Result<HashMap<String, Quote>> {
            Ok(HashMap::new())
        }

        fn get_sparse_asset_market_facts(
            &self,
            _requests: &[(String, NaiveDate)],
        ) -> Result<crate::quotes::SparseAssetMarketFacts> {
            Err(Error::Unexpected(
                "RecordingQuoteService::get_sparse_asset_market_facts should not be called"
                    .to_string(),
            ))
        }

        fn get_latest_quotes_snapshot(
            &self,
            _asset_ids: &[String],
        ) -> Result<HashMap<String, LatestQuoteSnapshot>> {
            Ok(HashMap::new())
        }

        fn get_latest_quotes_pair(
            &self,
            _symbols: &[String],
        ) -> Result<HashMap<String, LatestQuotePair>> {
            unimplemented!()
        }

        fn get_historical_quotes(&self, _symbol: &str) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        fn get_all_historical_quotes(&self) -> Result<HashMap<String, Vec<(NaiveDate, Quote)>>> {
            unimplemented!()
        }

        fn get_quotes_in_range(
            &self,
            _symbols: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        fn get_sparse_quotes_in_range(
            &self,
            symbols: &HashSet<String>,
            _start: NaiveDate,
            end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            // Include earlier quotes for carry-forward, with the latest update
            // winning for each asset/date as it does in the quote store.
            let mut quotes = std::collections::BTreeMap::new();
            for quote in self.updated_quotes.lock().unwrap().iter() {
                let date = quote.timestamp.date_naive();
                if symbols.contains(&quote.asset_id) && date <= end {
                    quotes.insert((quote.asset_id.clone(), date), quote.clone());
                }
            }
            Ok(quotes.into_values().collect())
        }

        fn get_quotes_in_range_filled(
            &self,
            _symbols: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn get_daily_quotes(
            &self,
            _asset_ids: &HashSet<String>,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<HashMap<NaiveDate, HashMap<String, Quote>>> {
            unimplemented!()
        }

        async fn add_quote(&self, _quote: &Quote) -> Result<Quote> {
            unimplemented!()
        }

        async fn update_quote(&self, quote: Quote) -> Result<Quote> {
            self.updated_quotes.lock().unwrap().push(quote.clone());
            Ok(quote)
        }

        async fn delete_quote(&self, _quote_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn bulk_upsert_quotes(&self, _quotes: Vec<Quote>) -> Result<usize> {
            unimplemented!()
        }

        async fn search_symbol(&self, _query: &str) -> Result<Vec<SymbolSearchResult>> {
            unimplemented!()
        }

        async fn search_symbol_with_currency(
            &self,
            _query: &str,
            _account_currency: Option<&str>,
        ) -> Result<Vec<SymbolSearchResult>> {
            unimplemented!()
        }

        async fn resolve_symbol_quote(
            &self,
            _symbol: &str,
            _exchange_mic: Option<&str>,
            _instrument_type: Option<&InstrumentType>,
            _quote_ccy: Option<&str>,
            _preferred_provider: Option<&str>,
            _provider_symbol: Option<&str>,
        ) -> Result<ResolvedQuote> {
            unimplemented!()
        }

        async fn get_asset_profile(&self, _asset: &Asset) -> Result<ProviderProfile> {
            unimplemented!()
        }

        async fn fetch_quotes_from_provider(
            &self,
            _asset_id: &str,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn fetch_quotes_for_symbol(
            &self,
            _symbol: &str,
            _currency: &str,
            _start: NaiveDate,
            _end: NaiveDate,
        ) -> Result<Vec<Quote>> {
            unimplemented!()
        }

        async fn sync(
            &self,
            _mode: SyncMode,
            _asset_ids: Option<Vec<String>>,
        ) -> Result<SyncResult> {
            unimplemented!()
        }

        async fn resync(&self, _asset_ids: Option<Vec<String>>) -> Result<SyncResult> {
            unimplemented!()
        }

        async fn refresh_sync_state(&self) -> Result<()> {
            unimplemented!()
        }

        fn get_sync_plan(&self) -> Result<Vec<SymbolSyncPlan>> {
            unimplemented!()
        }

        async fn handle_activity_created(
            &self,
            _symbol: &str,
            _activity_date: NaiveDate,
        ) -> Result<()> {
            Ok(())
        }

        async fn handle_activity_deleted(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        async fn delete_sync_state(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        fn get_symbols_needing_sync(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        fn get_sync_state(&self, _symbol: &str) -> Result<Option<QuoteSyncState>> {
            Ok(None)
        }

        async fn mark_profile_enriched(&self, _symbol: &str) -> Result<()> {
            Ok(())
        }

        fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        async fn update_position_status_from_holdings(
            &self,
            _current_holdings: &HashMap<String, Decimal>,
        ) -> Result<()> {
            Ok(())
        }

        fn get_sync_states_with_errors(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(vec![])
        }

        async fn reset_sync_errors(&self, _asset_ids: &[String]) -> Result<()> {
            Ok(())
        }

        async fn reset_sync_state_for_profile_change(&self, _asset_id: &str) -> Result<()> {
            Ok(())
        }

        async fn get_providers_info(&self) -> Result<Vec<ProviderInfo>> {
            Ok(vec![])
        }

        async fn update_provider_settings(
            &self,
            _provider_id: &str,
            _priority: i32,
            _enabled: bool,
        ) -> Result<()> {
            Ok(())
        }

        async fn check_quotes_import(
            &self,
            _content: &[u8],
            _has_header_row: bool,
        ) -> Result<Vec<QuoteImport>> {
            Ok(vec![])
        }

        async fn import_quotes(
            &self,
            quotes: Vec<QuoteImport>,
            _overwrite: bool,
        ) -> Result<Vec<QuoteImport>> {
            Ok(quotes)
        }
    }

    // --- Mock ActivityRepository ---
    #[derive(Clone, Default)]
    pub(crate) struct MockActivityRepository {
        activities: Arc<Mutex<Vec<Activity>>>,
        /// Accounts whose rows `get_activities` leaves out, as storage does.
        archived_accounts: Arc<Mutex<HashSet<String>>>,
        /// Writes fail as SQLite does when another writer stored the same
        /// idempotency key after the service's duplicate check.
        idempotency_conflict_on_write: Arc<std::sync::atomic::AtomicBool>,
        /// When this "device" applied the description migration, as storage
        /// reads it from Diesel's migration table.
        description_migrated_at: Arc<Mutex<Option<DateTime<Utc>>>>,
        /// The payee names the stored rows' sources gave, by activity.
        imported_payees: Arc<Mutex<HashMap<String, String>>>,
    }

    impl MockActivityRepository {
        fn new() -> Self {
            Self::default()
        }

        fn apply_description_migration(&self) {
            // Rows stored so far come strictly before this point.
            std::thread::sleep(std::time::Duration::from_millis(2));
            *self.description_migrated_at.lock().unwrap() = Some(Utc::now());
            std::thread::sleep(std::time::Duration::from_millis(2));
            // The migration copies the notes of CSV rows into the description.
            for row in self.activities.lock().unwrap().iter_mut() {
                if row.source_system.as_deref() == Some("CSV") && row.description.is_none() {
                    row.description = row.notes.clone();
                }
            }
        }

        fn add_activity(&self, activity: Activity) {
            self.activities.lock().unwrap().push(activity);
        }

        fn fail_writes_with_idempotency_conflict(&self) {
            self.idempotency_conflict_on_write
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }

        fn idempotency_conflict(&self) -> Result<()> {
            if self
                .idempotency_conflict_on_write
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(Error::Database(DatabaseError::UniqueViolation(
                    "UNIQUE constraint failed: activities.idempotency_key".to_string(),
                )));
            }
            Ok(())
        }

        fn archive_account(&self, account_id: &str) {
            self.archived_accounts
                .lock()
                .unwrap()
                .insert(account_id.to_string());
        }
    }

    #[derive(Clone, Default)]
    struct MockImportRunRepository {
        runs: Arc<Mutex<Vec<ImportRun>>>,
    }

    #[async_trait]
    impl ImportRunRepositoryTrait for MockImportRunRepository {
        async fn create(&self, import_run: ImportRun) -> Result<ImportRun> {
            self.runs.lock().unwrap().push(import_run.clone());
            Ok(import_run)
        }

        async fn update(&self, import_run: ImportRun) -> Result<ImportRun> {
            let mut runs = self.runs.lock().unwrap();
            if let Some(existing) = runs.iter_mut().find(|run| run.id == import_run.id) {
                *existing = import_run.clone();
            } else {
                runs.push(import_run.clone());
            }
            Ok(import_run)
        }

        fn get_by_id(&self, id: &str) -> Result<Option<ImportRun>> {
            Ok(self
                .runs
                .lock()
                .unwrap()
                .iter()
                .find(|run| run.id == id)
                .cloned())
        }

        fn get_recent_for_account(&self, account_id: &str, limit: i64) -> Result<Vec<ImportRun>> {
            Ok(self
                .runs
                .lock()
                .unwrap()
                .iter()
                .filter(|run| run.account_id == account_id)
                .take(limit.max(0) as usize)
                .cloned()
                .collect())
        }
    }

    fn parse_test_activity_datetime(activity_date: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(activity_date)
            .map(|dt| dt.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDate::parse_from_str(activity_date, "%Y-%m-%d")
                    .map(|date| date.and_hms_opt(0, 0, 0).unwrap().and_utc())
            })
            .unwrap_or_else(|_| Utc::now())
    }

    #[async_trait]
    impl ActivityRepositoryTrait for MockActivityRepository {
        fn imported_payee_names(&self, activity_ids: &[String]) -> Result<HashMap<String, String>> {
            let names = self.imported_payees.lock().unwrap();
            Ok(activity_ids
                .iter()
                .filter_map(|id| Some((id.clone(), names.get(id)?.clone())))
                .collect())
        }

        fn imported_before_description(&self, activity_ids: &[String]) -> Result<HashSet<String>> {
            let Some(migrated_at) = *self.description_migrated_at.lock().unwrap() else {
                return Ok(HashSet::new());
            };
            Ok(self
                .activities
                .lock()
                .unwrap()
                .iter()
                .filter(|row| {
                    activity_ids.contains(&row.id)
                        && row.source_system.as_deref() == Some("CSV")
                        && row.created_at < migrated_at
                })
                .map(|row| row.id.clone())
                .collect())
        }

        fn preview_split_effect(&self, update: &ActivityUpdate) -> Result<ActivitySplitEffect> {
            self.get_activity(&update.id)?;
            Ok(ActivitySplitEffect {
                activity_id: update.id.clone(),
                removed_splits: 0,
                has_retained_category_assignment: false,
                fingerprint: "mock-review".into(),
            })
        }
        fn get_activity(&self, activity_id: &str) -> Result<Activity> {
            let activities = self.activities.lock().unwrap();
            activities
                .iter()
                .find(|a| a.id == activity_id)
                .cloned()
                .ok_or_else(|| Error::Unexpected("Activity not found".to_string()))
        }

        fn get_activities(&self) -> Result<Vec<Activity>> {
            let archived = self.archived_accounts.lock().unwrap();
            Ok(self
                .activities
                .lock()
                .unwrap()
                .iter()
                .filter(|a| !archived.contains(&a.account_id))
                .cloned()
                .collect())
        }

        fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>> {
            Ok(self.activities.lock().unwrap().clone())
        }

        fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>> {
            Ok(self
                .activities
                .lock()
                .unwrap()
                .iter()
                .filter(|activity| activity.account_id == account_id)
                .cloned()
                .collect())
        }

        fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>> {
            Ok(self
                .activities
                .lock()
                .unwrap()
                .iter()
                .filter(|activity| account_ids.contains(&activity.account_id))
                .cloned()
                .collect())
        }

        fn get_trading_activities(&self) -> Result<Vec<Activity>> {
            unimplemented!()
        }

        fn get_income_activities(&self) -> Result<Vec<Activity>> {
            unimplemented!()
        }

        fn get_contribution_activities(
            &self,
            _account_ids: &[String],
            _start_date: chrono::DateTime<chrono::Utc>,
            _end_date: chrono::DateTime<chrono::Utc>,
        ) -> Result<Vec<crate::limits::ContributionActivity>> {
            unimplemented!()
        }

        fn search_activities(
            &self,
            _page: i64,
            _page_size: i64,
            _account_id_filter: Option<Vec<String>>,
            _activity_type_filter: Option<Vec<String>>,
            _asset_id_keyword: Option<String>,
            _sort: Option<Sort>,
            _is_draft_filter: Option<bool>,
            _date_from: Option<chrono::NaiveDate>,
            _date_to: Option<chrono::NaiveDate>,
            _instrument_type_filter: Option<Vec<String>>,
            _activity_id_filter: Option<Vec<String>>,
        ) -> Result<ActivitySearchResponse> {
            unimplemented!()
        }

        async fn create_activity(&self, new_activity: NewActivity) -> Result<Activity> {
            use crate::activities::ActivityStatus;
            // Extract asset_id before consuming other fields
            let asset_id = new_activity.get_symbol_id().map(|s| s.to_string());
            let metadata = new_activity
                .metadata
                .as_deref()
                .and_then(|metadata| serde_json::from_str(metadata).ok());
            let activity_date = parse_test_activity_datetime(&new_activity.activity_date);
            let generated_id = new_activity.id.unwrap_or_else(|| {
                format!("test-id-{}", self.activities.lock().unwrap().len() + 1)
            });
            let activity = Activity {
                description: crate::activities::stored_description(new_activity.description),
                id: generated_id,
                account_id: new_activity.account_id,
                asset_id,
                activity_type: new_activity.activity_type,
                activity_type_override: None,
                source_type: None,
                subtype: new_activity.subtype,
                status: new_activity.status.unwrap_or(ActivityStatus::Posted),
                activity_date,
                settlement_date: None,
                quantity: new_activity.quantity,
                unit_price: new_activity.unit_price,
                amount: new_activity.amount,
                fee: new_activity.fee,
                tax: new_activity.tax,
                currency: new_activity.currency,
                fx_rate: new_activity.fx_rate,
                notes: new_activity.notes,
                metadata,
                source_system: new_activity.source_system,
                source_record_id: None,
                source_group_id: new_activity.source_group_id,
                idempotency_key: new_activity.idempotency_key,
                import_run_id: None,
                is_user_modified: false,
                // Mirrors the storage mapping: absent means not flagged.
                needs_review: new_activity.needs_review.unwrap_or(false),
                created_at: Utc::now(),
                updated_at: Utc::now(),
            };
            self.activities.lock().unwrap().push(activity.clone());
            Ok(activity)
        }

        async fn update_activity(&self, activity_update: ActivityUpdate) -> Result<Activity> {
            let mut activities = self.activities.lock().unwrap();
            let existing = activities
                .iter_mut()
                .find(|activity| activity.id == activity_update.id)
                .ok_or_else(|| Error::Unexpected("Activity not found".to_string()))?;
            let asset_id_patch = activity_update.asset.as_ref().map(|asset| asset.id.clone());

            existing.account_id = activity_update.account_id;
            if let Some(asset_id) = asset_id_patch {
                existing.asset_id = asset_id;
            }
            existing.activity_type = activity_update.activity_type;
            existing.activity_date = parse_test_activity_datetime(&activity_update.activity_date);
            existing.subtype = match activity_update.subtype {
                Some(subtype) if subtype.trim().is_empty() => None,
                Some(subtype) => Some(subtype),
                None => existing.subtype.clone(),
            };
            existing.activity_date = parse_test_activity_datetime(&activity_update.activity_date);
            existing.quantity = activity_update.quantity.unwrap_or(existing.quantity);
            existing.unit_price = activity_update.unit_price.unwrap_or(existing.unit_price);
            existing.amount = activity_update.amount.unwrap_or(existing.amount);
            existing.fee = activity_update.fee.unwrap_or(existing.fee);
            existing.tax = activity_update.tax.unwrap_or(existing.tax);
            existing.status = activity_update.status.unwrap_or(existing.status.clone());
            existing.needs_review = activity_update
                .needs_review
                .unwrap_or(existing.needs_review);
            existing.currency = activity_update.currency;
            existing.fx_rate = activity_update.fx_rate.unwrap_or(existing.fx_rate);
            if let Some(notes) = activity_update.notes {
                existing.notes = notes;
            }
            if let Some(description) = activity_update.description {
                existing.description = crate::activities::stored_description(Some(description));
            }
            // Mirror the storage repository: a patch without metadata keeps
            // the stored blob; a supplied blob replaces it.
            existing.metadata = match activity_update.metadata {
                Some(raw) => serde_json::from_str(&raw).ok(),
                None => existing.metadata.take(),
            };
            existing.updated_at = Utc::now();

            Ok(existing.clone())
        }

        async fn delete_activity(&self, activity_id: String) -> Result<Activity> {
            let mut activities = self.activities.lock().unwrap();
            let index = activities
                .iter()
                .position(|activity| activity.id == activity_id)
                .ok_or_else(|| Error::Unexpected("Activity not found".to_string()))?;
            Ok(activities.remove(index))
        }

        async fn link_transfer_activities(
            &self,
            activity_a_id: String,
            activity_b_id: String,
        ) -> Result<(Activity, Activity)> {
            let mut activities = self.activities.lock().unwrap();
            let mut linked = Vec::new();
            for activity in activities
                .iter_mut()
                .filter(|activity| activity.id == activity_a_id || activity.id == activity_b_id)
            {
                activity.source_group_id = Some(format!("link-{activity_a_id}-{activity_b_id}"));
                linked.push(activity.clone());
            }
            linked.sort_by_key(|activity| activity.effective_type() != ACTIVITY_TYPE_TRANSFER_IN);
            match <[Activity; 2]>::try_from(linked) {
                Ok([transfer_in, transfer_out]) => Ok((transfer_in, transfer_out)),
                Err(_) => Err(Error::Unexpected("both activities must exist".to_string())),
            }
        }

        async fn unlink_transfer_activities(
            &self,
            activity_a_id: String,
            activity_b_id: String,
        ) -> Result<(Activity, Activity)> {
            let mut activities = self.activities.lock().unwrap();
            let first_index = activities
                .iter()
                .position(|activity| activity.id == activity_a_id)
                .ok_or_else(|| {
                    crate::errors::Error::Unexpected("first activity not found".to_string())
                })?;
            let second_index = activities
                .iter()
                .position(|activity| activity.id == activity_b_id)
                .ok_or_else(|| {
                    crate::errors::Error::Unexpected("second activity not found".to_string())
                })?;

            let first = activities[first_index].clone();
            let second = activities[second_index].clone();
            let (transfer_in_index, transfer_out_index) =
                match (first.activity_type.as_str(), second.activity_type.as_str()) {
                    ("TRANSFER_IN", "TRANSFER_OUT") => (first_index, second_index),
                    ("TRANSFER_OUT", "TRANSFER_IN") => (second_index, first_index),
                    _ => {
                        return Err(crate::errors::Error::Unexpected(
                            "unlink requires transfer pair".to_string(),
                        ));
                    }
                };

            let transfer_in_group = activities[transfer_in_index].source_group_id.clone();
            let transfer_out_group = activities[transfer_out_index].source_group_id.clone();
            if transfer_in_group.is_none() || transfer_in_group != transfer_out_group {
                return Err(crate::errors::Error::Unexpected(
                    "transfer pair is not linked".to_string(),
                ));
            }

            let mut transfer_in = activities[transfer_in_index].clone();
            let mut transfer_out = activities[transfer_out_index].clone();
            transfer_in.source_group_id = None;
            transfer_in.metadata = Some(json!({ "flow": { "is_external": true } }));
            transfer_out.source_group_id = None;
            transfer_out.metadata = Some(json!({ "flow": { "is_external": true } }));
            transfer_in.updated_at = Utc::now();
            transfer_out.updated_at = Utc::now();

            activities[transfer_in_index] = transfer_in.clone();
            activities[transfer_out_index] = transfer_out.clone();

            Ok((transfer_in, transfer_out))
        }

        async fn mutate_and_link_transfer(
            &self,
            creates: Vec<NewActivity>,
            updates: Vec<ActivityUpdate>,
            activity_id: String,
            counterpart_id: Option<String>,
        ) -> Result<(Activity, Activity)> {
            self.idempotency_conflict()?;
            // Restore the snapshot on failure, like the SQLite transaction.
            let snapshot = self.activities.lock().unwrap().clone();
            let result = async {
                let persisted = self
                    .bulk_mutate_activities(creates, updates, Vec::new())
                    .await?;
                let counterpart_id = counterpart_id
                    .or_else(|| {
                        persisted
                            .created
                            .first()
                            .map(|activity| activity.id.clone())
                    })
                    .ok_or_else(|| Error::Unexpected("New transfer leg was not returned".into()))?;
                self.link_transfer_activities(activity_id, counterpart_id)
                    .await
            }
            .await;
            if result.is_err() {
                *self.activities.lock().unwrap() = snapshot;
            }
            result
        }

        async fn bulk_mutate_activities(
            &self,
            creates: Vec<NewActivity>,
            updates: Vec<ActivityUpdate>,
            delete_ids: Vec<String>,
        ) -> Result<ActivityBulkMutationResult> {
            let mut deleted = Vec::new();
            for delete_id in delete_ids {
                deleted.push(self.delete_activity(delete_id).await?);
            }

            let mut created = Vec::new();
            for new_activity in creates {
                let activity = self.create_activity(new_activity).await?;
                created.push(activity);
            }
            let mut updated = Vec::new();
            for update in updates {
                let activity = self.update_activity(update).await?;
                updated.push(activity);
            }
            Ok(ActivityBulkMutationResult {
                created,
                updated,
                deleted,
                created_mappings: Vec::new(),
                errors: Vec::new(),
            })
        }

        async fn create_activities(&self, activities: Vec<NewActivity>) -> Result<usize> {
            self.create_activities_returning(activities)
                .await
                .map(|rows| rows.len())
        }
        async fn create_activities_returning(
            &self,
            _activities: Vec<NewActivity>,
        ) -> Result<Vec<Activity>> {
            self.idempotency_conflict()?;
            let mut stored = self.activities.lock().unwrap();
            let mut created = Vec::new();
            for new_activity in _activities {
                let asset_id = new_activity.get_symbol_id().map(|s| s.to_string());
                let metadata = new_activity
                    .metadata
                    .as_deref()
                    .and_then(|metadata| serde_json::from_str(metadata).ok());
                let activity_date = parse_test_activity_datetime(&new_activity.activity_date);
                let row = Activity {
                    description: crate::activities::stored_description(new_activity.description),
                    id: new_activity
                        .id
                        .unwrap_or_else(|| format!("test-id-{}", stored.len() + 1)),
                    account_id: new_activity.account_id,
                    asset_id,
                    activity_type: new_activity.activity_type,
                    activity_type_override: None,
                    source_type: None,
                    subtype: None,
                    status: new_activity
                        .status
                        .unwrap_or(crate::activities::ActivityStatus::Posted),
                    activity_date,
                    settlement_date: None,
                    quantity: new_activity.quantity,
                    unit_price: new_activity.unit_price,
                    amount: new_activity.amount,
                    fee: new_activity.fee,
                    tax: new_activity.tax,
                    currency: new_activity.currency,
                    fx_rate: new_activity.fx_rate,
                    notes: new_activity.notes,
                    metadata,
                    source_system: new_activity.source_system,
                    source_record_id: new_activity.source_record_id,
                    source_group_id: new_activity.source_group_id,
                    idempotency_key: new_activity.idempotency_key,
                    import_run_id: new_activity.import_run_id,
                    is_user_modified: false,
                    needs_review: new_activity.needs_review.unwrap_or(false),
                    created_at: Utc::now(),
                    updated_at: Utc::now(),
                };
                stored.push(row.clone());
                created.push(row);
            }
            Ok(created)
        }

        fn get_first_activity_date(
            &self,
            _account_ids: Option<&[String]>,
        ) -> Result<Option<DateTime<Utc>>> {
            unimplemented!()
        }

        fn get_import_mapping(
            &self,
            _account_id: &str,
            _context_kind: &str,
        ) -> Result<Option<ImportMapping>> {
            unimplemented!()
        }

        async fn save_import_mapping(&self, _mapping: &ImportMapping) -> Result<()> {
            unimplemented!()
        }

        async fn link_account_template(
            &self,
            _account_id: &str,
            _template_id: &str,
            _context_kind: &str,
        ) -> Result<()> {
            unimplemented!()
        }

        fn list_import_templates(&self) -> Result<Vec<ImportTemplate>> {
            Ok(Vec::new())
        }

        fn get_import_template(&self, _template_id: &str) -> Result<Option<ImportTemplate>> {
            Ok(None)
        }

        async fn save_import_template(&self, _template: &ImportTemplate) -> Result<()> {
            unimplemented!()
        }

        async fn delete_import_template(&self, _template_id: &str) -> Result<()> {
            unimplemented!()
        }

        fn get_broker_sync_profile(
            &self,
            _account_id: &str,
            _source_system: &str,
        ) -> Result<Option<ImportTemplate>> {
            Ok(None)
        }

        async fn save_broker_sync_profile(&self, _template: &ImportTemplate) -> Result<()> {
            Ok(())
        }

        async fn link_broker_sync_profile(
            &self,
            _account_id: &str,
            _template_id: &str,
            _source_system: &str,
        ) -> Result<()> {
            Ok(())
        }

        fn get_income_activities_data(
            &self,
            _account_ids: Option<&[String]>,
        ) -> Result<Vec<IncomeData>> {
            unimplemented!()
        }

        fn get_first_activity_date_overall(&self) -> Result<DateTime<Utc>> {
            unimplemented!()
        }

        fn get_activity_bounds_for_assets(
            &self,
            _asset_ids: &[String],
        ) -> Result<
            std::collections::HashMap<
                String,
                (Option<chrono::NaiveDate>, Option<chrono::NaiveDate>),
            >,
        > {
            Ok(std::collections::HashMap::new())
        }

        fn get_holdings_snapshot_bounds_for_assets(
            &self,
            _asset_ids: &[String],
        ) -> Result<
            std::collections::HashMap<
                String,
                (Option<chrono::NaiveDate>, Option<chrono::NaiveDate>),
            >,
        > {
            Ok(std::collections::HashMap::new())
        }

        fn check_existing_duplicates(
            &self,
            idempotency_keys: &[String],
        ) -> Result<std::collections::HashMap<String, String>> {
            let stored = self.activities.lock().unwrap();
            let mut map = std::collections::HashMap::new();
            for requested_key in idempotency_keys {
                if let Some(existing) = stored
                    .iter()
                    .find(|a| a.idempotency_key.as_deref() == Some(requested_key.as_str()))
                {
                    map.insert(requested_key.clone(), existing.id.clone());
                }
            }
            Ok(map)
        }
        async fn bulk_upsert(
            &self,
            _activities: Vec<crate::activities::ActivityUpsert>,
        ) -> Result<crate::activities::BulkUpsertResult> {
            unimplemented!()
        }

        async fn reassign_asset(&self, _old_asset_id: &str, _new_asset_id: &str) -> Result<u32> {
            Ok(0)
        }

        async fn get_activity_accounts_and_currencies_by_asset_id(
            &self,
            _asset_id: &str,
        ) -> Result<(Vec<String>, Vec<String>)> {
            Ok((Vec::new(), Vec::new()))
        }
    }
    // Helper to create a test account
    fn create_test_account(id: &str, currency: &str) -> Account {
        Account {
            id: id.to_string(),
            name: format!("Test Account {}", id),
            account_type: "SECURITIES".to_string(),
            currency: currency.to_string(),
            is_default: false,
            is_active: true,
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
            platform_id: None,
            group: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: crate::accounts::TrackingMode::NotSet,
        }
    }

    // Helper to create a test asset
    fn create_test_asset(id: &str, currency: &str) -> Asset {
        Asset {
            id: id.to_string(),
            display_code: Some(id.to_string()),
            quote_ccy: currency.to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        }
    }

    /// Create a test asset with proper instrument fields for matching
    fn create_test_asset_with_instrument(
        id: &str,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<InstrumentType>,
        currency: &str,
    ) -> Asset {
        Asset {
            id: id.to_string(),
            display_code: Some(symbol.to_string()),
            instrument_symbol: Some(symbol.to_string()),
            instrument_exchange_mic: exchange_mic.map(|s| s.to_string()),
            instrument_type,
            quote_ccy: currency.to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        }
    }

    fn create_test_asset_with_instrument_and_isin(
        id: &str,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<InstrumentType>,
        currency: &str,
        isin: &str,
    ) -> Asset {
        let mut asset =
            create_test_asset_with_instrument(id, symbol, exchange_mic, instrument_type, currency);
        asset.metadata = Some(json!({ "identifiers": { "isin": isin } }));
        asset
    }

    fn create_stored_activity(id: &str, account_id: &str, asset_id: Option<&str>) -> Activity {
        Activity {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: asset_id.map(|s| s.to_string()),
            activity_type: "BUY".to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: Utc::now(),
            settlement_date: None,
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            amount: Some(dec!(100)),
            fee: Some(dec!(0)),
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    struct TransferActivitySeed<'a> {
        id: &'a str,
        account_id: &'a str,
        activity_type: &'a str,
        date: &'a str,
        amount: Option<Decimal>,
        currency: &'a str,
        asset_id: Option<&'a str>,
        quantity: Option<Decimal>,
        unit_price: Option<Decimal>,
    }

    fn create_transfer_activity(seed: TransferActivitySeed<'_>) -> Activity {
        Activity {
            description: None,
            id: seed.id.to_string(),
            account_id: seed.account_id.to_string(),
            asset_id: seed.asset_id.map(str::to_string),
            activity_type: seed.activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: parse_test_activity_datetime(seed.date),
            settlement_date: None,
            quantity: seed.quantity,
            unit_price: seed.unit_price,
            amount: seed.amount,
            fee: Some(dec!(0)),
            tax: None,
            currency: seed.currency.to_string(),
            fx_rate: None,
            notes: None,
            metadata: Some(json!({ "flow": { "is_external": true } })),
            source_system: Some("MANUAL".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            needs_review: false,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn create_cash_transfer_activity(
        id: &str,
        account_id: &str,
        activity_type: &str,
        date: &str,
        amount: Decimal,
        currency: &str,
    ) -> Activity {
        create_transfer_activity(TransferActivitySeed {
            id,
            account_id,
            activity_type,
            date,
            amount: Some(amount),
            currency,
            asset_id: None,
            quantity: None,
            unit_price: None,
        })
    }

    fn create_security_transfer_activity(
        id: &str,
        account_id: &str,
        activity_type: &str,
        date: &str,
        asset_id: &str,
        quantity: Decimal,
        unit_price: Decimal,
    ) -> Activity {
        create_transfer_activity(TransferActivitySeed {
            id,
            account_id,
            activity_type,
            date,
            amount: None,
            currency: "USD",
            asset_id: Some(asset_id),
            quantity: Some(quantity),
            unit_price: Some(unit_price),
        })
    }

    fn create_test_activity_update(
        id: &str,
        account_id: &str,
        asset: Option<AssetResolutionInput>,
        currency: &str,
    ) -> ActivityUpdate {
        ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Some(dec!(1))),
            unit_price: Some(Some(dec!(100))),
            currency: currency.to_string(),
            fee: Some(Some(dec!(0))),
            tax: None,
            amount: Some(Some(dec!(100))),
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        }
    }

    #[tokio::test]
    async fn test_create_security_transfer_preserves_preexisting_amount_behavior() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        let mut asset = create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset.quote_mode = QuoteMode::Manual;
        asset_service.add_asset(asset);

        let quote_service = Arc::new(RecordingQuoteService::default());
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service.clone(),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("transfer-1".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "TRANSFER_IN".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(10)),
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(80)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("security transfer should be created");

        assert_eq!(created.amount, Some(dec!(80)));
        assert_eq!(created.unit_price, None);
        assert!(
            quote_service.updated_quotes().is_empty(),
            "transfer unit_price is book basis and must not be written as a quote"
        );
    }

    #[tokio::test]
    async fn test_option_expiry_fix_moves_a_stock_expiry_onto_its_contract() {
        // #2655: the broker sent the expiry with only the underlying stock and
        // no units. The fix moves it onto the one contract held that day.
        use crate::health::fixes::option_expiry::tests::held;
        use crate::health::fixes::{
            match_option_expiry_contracts, MatchOptionExpiryContractsPayload,
        };

        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("fhsa", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "rgld",
            "RGLD",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "rgld-c195",
            "RGLD260717C00195000",
            None,
            Some(InstrumentType::Option),
            "USD",
        ));
        let at: DateTime<Utc> = "2026-07-17T21:30:00Z".parse().unwrap();
        let mut expiry = create_stored_activity("exp", "fhsa", Some("rgld"));
        expiry.activity_type = "ADJUSTMENT".to_string();
        expiry.subtype = Some("OPTION_EXPIRY".to_string());
        expiry.activity_date = at;
        expiry.quantity = Some(dec!(0));
        expiry.unit_price = Some(dec!(0));
        expiry.amount = Some(dec!(0));
        expiry.notes = Some("Option expired: RGLD".to_string());
        expiry.needs_review = true;
        activity_repository.add_activity(expiry);
        let mut buy = create_stored_activity("buy", "fhsa", Some("rgld-c195"));
        buy.activity_date = "2026-07-13T14:17:00Z".parse().unwrap();
        buy.quantity = Some(dec!(2));
        buy.unit_price = Some(dec!(2.5));
        buy.amount = Some(dec!(500));
        activity_repository.add_activity(buy);
        // The engine over the stored rows, with the facts the coordinator gives it.
        let project = || {
            use crate::portfolio::coordinator::{raw_activity, raw_asset};
            use wealthfolio_portfolio_engine::model::{Currency, Policy, RawAccount, RawFacts};
            let raw = RawFacts {
                policy: Policy::new(
                    Currency::parse("USD").unwrap(),
                    chrono_tz::UTC,
                    NaiveDate::from_ymd_opt(2026, 7, 31).unwrap(),
                ),
                accounts: vec![RawAccount {
                    id: "fhsa".to_string(),
                    currency: "USD".to_string(),
                    account_type: "SECURITIES".to_string(),
                    tracking_mode: "TRANSACTIONS".to_string(),
                    is_archived: false,
                    cost_basis_method: None,
                }],
                assets: asset_service
                    .get_assets()
                    .unwrap()
                    .iter()
                    .map(raw_asset)
                    .collect(),
                activities: activity_repository
                    .get_activities()
                    .unwrap()
                    .iter()
                    .map(raw_activity)
                    .collect(),
                quotes: Vec::new(),
                fx_rates: Vec::new(),
                observed_snapshots: Vec::new(),
            };
            wealthfolio_portfolio_engine::Engine::new(raw)
                .unwrap()
                .project()
                .unwrap()
        };
        let before = project();
        assert!(before
            .rejected_activities()
            .iter()
            .any(|id| id.as_str() == "exp"));
        assert!(
            before.disposals.is_empty(),
            "the stock-keyed expiry closes nothing"
        );
        let activity_service = Arc::new(ActivityService::new(
            activity_repository.clone(),
            account_service.clone(),
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        ));
        let snapshots = Arc::new(held(&[("fhsa", "2026-07-17", &[("rgld-c195", 2)])]));
        // The check's timezone travels in the payload; none is configured.
        let payload = |ids: &[&str]| MatchOptionExpiryContractsPayload {
            activity_ids: ids.iter().map(|id| id.to_string()).collect(),
            timezone: Some("America/Toronto".to_string()),
        };

        let moved = match_option_expiry_contracts(
            activity_service.clone(),
            account_service.clone(),
            asset_service.clone(),
            snapshots.clone(),
            payload(&["exp"]),
            None,
        )
        .await
        .expect("the expiry has one matching contract");

        assert_eq!(moved, 1);
        let stored = activity_repository.get_activity("exp").unwrap();
        assert_eq!(stored.asset_id.as_deref(), Some("rgld-c195"));
        assert_eq!(stored.quantity, Some(dec!(2)));
        assert_eq!(stored.subtype.as_deref(), Some("OPTION_EXPIRY"));
        assert_eq!(stored.activity_date, at);
        assert_eq!(stored.notes.as_deref(), Some("Option expired: RGLD"));
        assert!(!stored.needs_review);

        // The engine now closes the contracts at zero proceeds: the premium
        // paid is the realized loss.
        let after = project();
        assert!(after.rejected_activities().is_empty());
        let realized: Decimal = after
            .disposals
            .iter()
            .filter(|disposal| disposal.asset.as_str() == "rgld-c195")
            .map(|disposal| {
                assert_eq!(disposal.proceeds, Decimal::ZERO);
                disposal.realized_pnl
            })
            .sum();
        assert_eq!(realized, dec!(-500));
        let account = &after.final_state.accounts
            [&wealthfolio_portfolio_engine::model::AccountId::new("fhsa")];
        let contract = account
            .positions
            .get(&wealthfolio_portfolio_engine::model::AssetId::new(
                "rgld-c195",
            ));
        assert!(contract.is_none_or(|position| position.quantity.is_zero()));

        // Applying again finds nothing left to move.
        let again = match_option_expiry_contracts(
            activity_service,
            account_service,
            asset_service,
            snapshots,
            payload(&["exp"]),
            None,
        )
        .await;
        assert!(again.is_err());
    }

    #[tokio::test]
    async fn test_update_recalculates_trade_in_activity_currency_when_quote_currency_differs() {
        // The patch declares CAD, so its quantity and unit price recalculate a
        // CAD final. The asset's USD quote currency is valuation metadata.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-usd", "USD"));
        account_service.add_account(create_test_account("acc-cad", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));

        let mut existing = create_stored_activity("activity-1", "acc-usd", Some("asset-aapl"));
        existing.amount = Some(dec!(100));
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(100));
        existing.currency = "USD".to_string();
        activity_repository
            .activities
            .lock()
            .unwrap()
            .push(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-1".to_string(),
                account_id: "acc-cad".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(70))),
                currency: "CAD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update should succeed");

        assert_eq!(updated.account_id, "acc-cad");
        assert_eq!(updated.amount, Some(dec!(140)));
        assert!(!updated.needs_review);
        assert_eq!(updated.quantity, Some(dec!(2)));
        assert_eq!(updated.unit_price, Some(dec!(70)));
    }

    #[tokio::test]
    async fn test_update_recalculates_trade_when_quote_currency_matches() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        let mut existing = create_stored_activity("activity-recalc", "acc-usd", Some("asset-aapl"));
        existing.amount = Some(dec!(100));
        existing.currency = "USD".to_string();
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-recalc".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(70))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update should succeed");

        assert_eq!(updated.amount, Some(dec!(140)));
        assert_eq!(updated.quantity, Some(dec!(2)));
        assert_eq!(updated.unit_price, Some(dec!(70)));
    }

    #[tokio::test]
    async fn test_update_cross_quote_bond_uses_cash_multiplier_when_amount_is_omitted() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-cad", "CAD"));
        // Percent-of-par pricing is opt-in via explicit metadata; a default
        // bond stays at multiplier 1 (provider quotes are fraction-of-par).
        let mut bond = create_test_asset_with_instrument(
            "asset-bond",
            "US912828ZT58",
            None,
            Some(InstrumentType::Bond),
            "USD",
        );
        bond.metadata = Some(serde_json::json!({ "contractMultiplier": "0.01" }));
        asset_service.add_asset(bond);

        let mut existing = create_stored_activity("activity-1", "acc-cad", Some("asset-bond"));
        existing.amount = Some(dec!(990));
        existing.quantity = Some(dec!(1000));
        existing.unit_price = Some(dec!(99));
        existing.currency = "CAD".to_string();
        activity_repository
            .activities
            .lock()
            .unwrap()
            .push(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-1".to_string(),
                account_id: "acc-cad".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-bond".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(1000))),
                unit_price: Some(Some(dec!(98))),
                currency: "CAD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update should succeed");

        assert_eq!(updated.amount, Some(dec!(980)));
        assert_eq!(updated.quantity, Some(dec!(1000)));
        assert_eq!(updated.unit_price, Some(dec!(98)));
    }

    #[tokio::test]
    async fn test_update_uses_the_asset_multiplier_not_activity_metadata() {
        // A row carrying `contract_multiplier: 10` against a standard
        // 100-multiplier option asset: the asset wins. The metadata is a
        // creation-time seed, and this asset already exists.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-opt",
            "XSP240119C00500000",
            Some("XCBO"),
            Some(InstrumentType::Option),
            "USD",
        ));
        let mut existing = create_stored_activity("activity-mini", "acc-usd", Some("asset-opt"));
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(100));
        existing.amount = Some(dec!(1000)); // 1 x 100 x 10
        existing.metadata = Some(serde_json::json!({ "contract_multiplier": 10 }));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-mini".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-opt".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(7))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update should succeed");

        // The ASSET owns the multiplier: 2 x 7 x 100, not 2 x 7 x 10. A row
        // whose metadata disagrees with its asset is a misconfigured asset,
        // not a per-row override.
        assert_eq!(updated.amount, Some(dec!(1400)));
    }

    #[tokio::test]
    async fn test_create_cross_quote_mini_option_uses_the_assets_multiplier() {
        // The regression this ownership model exists for: a mini-option ASSET
        // carries multiplier 10, and a later trade entered without touching
        // the form's multiplier field must still price at 10 - never at the
        // form's 100 default. Nothing the row carries can outrank the asset.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-cad", "CAD"));
        let mut mini = create_test_asset_with_instrument(
            "asset-mini",
            "XSP240119C00500000",
            Some("XCBO"),
            Some(InstrumentType::Option),
            "USD",
        );
        mini.metadata = Some(serde_json::json!({
            crate::assets::CONTRACT_MULTIPLIER_METADATA_KEY: 10
        }));
        asset_service.add_asset(mini);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: None,
                account_id: "acc-cad".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-mini".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(2)),
                unit_price: Some(dec!(7)),
                currency: "CAD".to_string(),
                fee: Some(dec!(1)),
                tax: None,
                amount: None,
                status: None,
                notes: None,
                fx_rate: None,
                // No multiplier metadata: the form no longer sends its
                // untouched 100 default.
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("create should succeed");

        // 2 x 7 x 10 + 1 fee.
        assert_eq!(created.amount, Some(dec!(141)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn test_create_uses_the_asset_multiplier_not_activity_metadata() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-opt",
            "XSP240119C00500000",
            Some("XCBO"),
            Some(InstrumentType::Option),
            "USD",
        ));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: None,
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-opt".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(2)),
                unit_price: Some(dec!(7)),
                currency: "USD".to_string(),
                fee: Some(dec!(1)),
                tax: None,
                amount: None,
                status: None,
                notes: None,
                fx_rate: None,
                metadata: Some(r#"{"contract_multiplier": 10}"#.to_string()),
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("create should succeed");

        // The ASSET owns the multiplier: 2 x 7 x 100 + 1 fee. The row's own
        // `contract_multiplier` seeds a brand-new asset and nothing else, so
        // against this pre-existing 100-multiplier asset it is inert.
        assert_eq!(created.amount, Some(dec!(1401)));
    }

    #[tokio::test]
    async fn test_update_symbol_only_asset_replacement_recalculates_amount() {
        // Replacing the instrument with a not-yet-resolved symbol changes the
        // trade's economics even though no resolved asset id is in the patch;
        // the stored total must not survive onto a different asset unnoticed.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        let mut existing = create_stored_activity("activity-swap", "acc-usd", Some("asset-aapl"));
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(100));
        existing.amount = Some(dec!(123)); // deliberate custom total
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-swap".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("NVDA".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update should succeed");

        // Recalculated from qty x price for the replacement asset, and the
        // replaced custom total is surfaced for review.
        assert_eq!(updated.amount, Some(dec!(100)));
        assert!(updated.needs_review);
    }

    #[tokio::test]
    async fn test_update_never_changes_a_loan_payment_tag() {
        // An edit form sends back the metadata it loaded; a stale copy of the
        // loan tag must not undo a link made in the meantime.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-opt",
            "XSP240119C00500000",
            Some("XCBO"),
            Some(InstrumentType::Option),
            "USD",
        ));
        let mut existing = create_stored_activity("activity-tag", "acc-usd", Some("asset-opt"));
        existing.metadata = Some(serde_json::json!({ "loan_payment": { "loan_id": "current" } }));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-tag".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-opt".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(1))),
                unit_price: Some(Some(dec!(100))),
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: Some(
                    r#"{"loan_payment": {"loan_id": "stale"}, "contract_multiplier": 10}"#
                        .to_string(),
                ),
            })
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert_eq!(metadata["loan_payment"]["loan_id"], "current");
        assert_eq!(metadata["contract_multiplier"], 10);
    }

    #[tokio::test]
    async fn test_update_metadata_patch_merges_into_existing_metadata() {
        // A legacy client may still send the creation-time multiplier key;
        // the migration breadcrumb stored beside it must survive the patch.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-opt",
            "XSP240119C00500000",
            Some("XCBO"),
            Some(InstrumentType::Option),
            "USD",
        ));
        let mut existing = create_stored_activity("activity-meta", "acc-usd", Some("asset-opt"));
        existing.metadata = Some(serde_json::json!({
            "final_cash_migration": { "legacy_amount": "1000" }
        }));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-meta".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-opt".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(1))),
                unit_price: Some(Some(dec!(100))),
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: Some(r#"{"contract_multiplier": 10}"#.to_string()),
            })
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert_eq!(
            metadata.get("contract_multiplier").and_then(|v| v.as_f64()),
            Some(10.0),
            "patch key must land"
        );
        assert_eq!(
            metadata
                .get("final_cash_migration")
                .and_then(|v| v.get("legacy_amount"))
                .and_then(|v| v.as_str()),
            Some("1000"),
            "existing breadcrumb must survive the patch"
        );
    }

    #[tokio::test]
    async fn test_create_preserves_attested_custom_total_when_quote_currency_differs() {
        // The form attests this custom CAD total. Its disagreement with the
        // calculated CAD total is preserved regardless of USD asset quotes.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-cad", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: None,
                account_id: "acc-cad".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(140)),
                currency: "CAD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(150)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: Some(false),
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("create should succeed");

        assert_eq!(created.amount, Some(dec!(150)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn test_create_derives_missing_trade_amount_when_quote_currency_differs() {
        // The activity declares CAD, so quantity and unit price derive a CAD
        // final even though the asset is quoted in USD.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-cad", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: None,
                account_id: "acc-cad".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(140)),
                currency: "CAD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: None,
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("activity-currency derivation should succeed");

        assert_eq!(created.amount, Some(dec!(140)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn test_update_explicit_amount_clear_is_recanonicalized_when_derivable() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-aapl",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        activity_repository.add_activity(create_stored_activity(
            "activity-1",
            "acc-usd",
            Some("asset-aapl"),
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "activity-1".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-aapl".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(70))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(5))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("derivable cash should be recanonicalized");

        assert_eq!(updated.amount, Some(dec!(145)));
    }

    #[tokio::test]
    async fn test_create_cash_activity_rejects_missing_non_derivable_final_amount() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-usd", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );
        let mut activity = create_test_cash_create("deposit-1", "acc-usd", "DEPOSIT", "USD");
        activity.amount = None;

        let error = activity_service
            .create_activity(activity)
            .await
            .expect_err("missing final cash must not reach persistence");

        assert!(error.to_string().contains("require a final cash amount"));

        let mut reviewed = create_test_cash_create("deposit-reviewed", "acc-usd", "DEPOSIT", "USD");
        reviewed.amount = None;
        reviewed.needs_review = Some(true);
        let error = activity_service
            .create_activity(reviewed)
            .await
            .expect_err("an omitted status defaults to Posted and cannot bypass validation");
        assert!(error.to_string().contains("require a final cash amount"));

        let mut draft = create_test_cash_create("deposit-draft", "acc-usd", "DEPOSIT", "USD");
        draft.amount = None;
        draft.status = Some(ActivityStatus::Draft);
        draft.needs_review = Some(true);
        let error = activity_service
            .create_activity(draft)
            .await
            .expect_err("manual Draft creation cannot bypass final-cash validation");
        assert!(error.to_string().contains("require a final cash amount"));
    }

    #[tokio::test]
    async fn test_import_prepare_keeps_missing_final_cash_as_draft_for_review() {
        let account_service = Arc::new(MockAccountService::new());
        let account = create_test_account("acc-usd", "USD");
        account_service.add_account(account.clone());
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let mut activity = create_test_cash_create("deposit-import", "acc-usd", "DEPOSIT", "USD");
        activity.amount = None;

        let result = activity_service
            .prepare_activities_for_import(vec![activity], &account)
            .await
            .expect("import preparation");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.amount, None);
        assert_eq!(prepared.status, Some(ActivityStatus::Draft));
        assert_eq!(prepared.needs_review, Some(true));
    }

    #[tokio::test]
    async fn test_create_standalone_fee_copies_explicit_fee_when_amount_is_missing() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let mut activity = create_test_cash_create("fee-1", "acc-usd", "FEE", "USD");
        activity.amount = None;
        activity.fee = Some(dec!(4));

        let created = activity_service
            .create_activity(activity)
            .await
            .expect("standalone fee should copy its explicit charge");

        assert_eq!(created.amount, Some(dec!(4)));
    }

    #[tokio::test]
    async fn test_explicit_zero_cash_amount_remains_zero() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let mut activity = create_test_cash_create("deposit-zero", "acc-usd", "DEPOSIT", "USD");
        activity.amount = Some(Decimal::ZERO);

        let created = activity_service
            .create_activity(activity)
            .await
            .expect("explicit zero is a valid final amount");

        assert_eq!(created.amount, Some(Decimal::ZERO));
    }

    #[tokio::test]
    async fn draft_review_cannot_be_cleared_without_explicit_post() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let mut existing = create_stored_activity("deposit-draft", "acc-usd", None);
        existing.activity_type = "DEPOSIT".to_string();
        existing.status = ActivityStatus::Draft;
        existing.needs_review = true;
        existing.amount = Some(dec!(100));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let update = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: "deposit-draft".to_string(),
            account_id: "acc-usd".to_string(),
            asset: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: Some(false),
            notes: None,
            fx_rate: None,
            metadata: None,
        };

        let error = activity_service
            .update_activity(update)
            .await
            .expect_err("Draft approval requires an explicit post transition");
        assert!(error.to_string().contains("explicitly approved and posted"));
    }

    #[tokio::test]
    async fn valid_draft_review_is_posted_only_by_explicit_approval() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let mut existing = create_stored_activity("deposit-draft", "acc-usd", None);
        existing.activity_type = "DEPOSIT".to_string();
        existing.status = ActivityStatus::Draft;
        existing.needs_review = true;
        existing.amount = Some(dec!(100));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let approved = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "deposit-draft".to_string(),
                account_id: "acc-usd".to_string(),
                asset: None,
                activity_type: "DEPOSIT".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: Some(ActivityStatus::Posted),
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("valid Draft should post on explicit approval");

        assert_eq!(approved.status, ActivityStatus::Posted);
        assert!(!approved.needs_review);
    }

    #[tokio::test]
    async fn approving_flagged_custom_total_trade_clears_review() {
        // The grid approve action re-sends the stored custom amount alongside
        // `needs_review: Some(false)`. The recomputed confidence flag must not
        // override that explicit human approval.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-custom", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(1));
        existing.amount = Some(dec!(25)); // matches neither gross (20) nor final (21)
        existing.needs_review = true;
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let approved = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-custom".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(10))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(1))),
                tax: None,
                amount: Some(Some(dec!(25))),
                status: None,
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("approving a flagged Posted trade must succeed");

        assert!(!approved.needs_review);
        assert_eq!(approved.amount, Some(dec!(25)));
    }

    #[tokio::test]
    async fn editing_trade_to_custom_total_still_flags_review() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-edited", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(1));
        existing.amount = Some(dec!(21));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-edited".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(10))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(1))),
                tax: None,
                amount: Some(Some(dec!(30))),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("editing to a custom total is a valid update");

        assert!(updated.needs_review);
        assert_eq!(updated.amount, Some(dec!(30)));
    }

    #[tokio::test]
    async fn creating_trade_with_attested_custom_total_is_not_flagged() {
        // The form shows the calculated total next to the custom one; keeping
        // the custom value and submitting `needs_review: Some(false)` is the
        // user's confirmation, so the manual save path must not re-queue it.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let mut new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("buy-attested".to_string()),
            account_id: "acc-usd".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(2)),
            unit_price: Some(dec!(10)),
            currency: "USD".to_string(),
            fee: Some(dec!(1)),
            tax: None,
            amount: Some(dec!(30)), // matches neither gross (20) nor final (21)
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: Some(false),
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let created = activity_service
            .create_activity(new_activity.clone())
            .await
            .expect("attested custom total should be created");
        assert!(!created.needs_review);
        assert_eq!(created.amount, Some(dec!(30)));

        // Without the attestation the same mismatch still flags.
        new_activity.id = Some("buy-unattested".to_string());
        new_activity.idempotency_key = Some("buy-unattested-key".to_string());
        new_activity.needs_review = None;
        let created = activity_service
            .create_activity(new_activity)
            .await
            .expect("unattested custom total should be created");
        assert!(created.needs_review);
        assert_eq!(created.amount, Some(dec!(30)));
    }

    #[tokio::test]
    async fn attested_gross_matching_total_is_preserved_verbatim() {
        // An attested total is the user's number even when it equals the
        // derived gross (fee waived, or the fee booked as a separate FEE
        // activity); only unattested callers get the gross-to-final
        // conversion.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let mut new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("buy-gross-attested".to_string()),
            account_id: "acc-usd".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(5)),
            tax: None,
            amount: Some(dec!(1000)), // exactly qty x price
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: Some(false),
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let created = activity_service
            .create_activity(new_activity.clone())
            .await
            .expect("attested gross-equal total should be created");
        assert_eq!(created.amount, Some(dec!(1000)));
        assert!(!created.needs_review);

        // Without the attestation the same total converts to final.
        new_activity.id = Some("buy-gross-unattested".to_string());
        new_activity.idempotency_key = Some("buy-gross-unattested-key".to_string());
        new_activity.needs_review = None;
        let created = activity_service
            .create_activity(new_activity)
            .await
            .expect("unattested gross-equal total should be created");
        assert_eq!(created.amount, Some(dec!(1005)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn sync_prepare_ignores_attestation_for_mismatched_trade_total() {
        // Only manual saves carry a human attestation; a synced row claiming
        // `needs_review: Some(false)` must still flag a total that disagrees
        // with its own economics.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let account = create_test_account("acc-usd", "USD");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("sync-buy".to_string()),
                    account_id: "acc-usd".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("AAPL".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(1)),
                    unit_price: Some(dec!(100)),
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(150)),
                    status: Some(ActivityStatus::Posted),
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: Some(false),
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("sync-buy".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.needs_review, Some(true));
        assert_eq!(prepared.amount, Some(dec!(150)));
    }

    #[tokio::test]
    async fn batch_prepare_bond_broker_symbols_preserve_venues() {
        for import in [false, true] {
            let account_service = Arc::new(MockAccountService::new());
            let asset_service = Arc::new(MockAssetService::new());
            let account = create_test_account("acc-bonds", "CAD");
            account_service.add_account(account.clone());
            for (mic, currency) in [(None, "USD"), (Some("XTSE"), "CAD"), (Some("XNYS"), "USD")] {
                let key = mic.map_or_else(|| "BOND:ABC".into(), |mic| format!("BOND:ABC@{mic}"));
                let mut asset = create_test_asset_with_instrument(
                    &format!("bond-{}", mic.unwrap_or("unqualified")),
                    "ABC",
                    mic,
                    Some(InstrumentType::Bond),
                    currency,
                );
                asset.instrument_key = Some(key);
                asset_service.add_asset(asset);
            }
            let service = ActivityService::new(
                Arc::new(MockActivityRepository::new()),
                account_service,
                asset_service.clone(),
                Arc::new(MockFxService::new()),
                Arc::new(MockQuoteService),
            );
            let activities = [("XTSE", "CAD"), ("XNYS", "USD")]
                .into_iter()
                .map(|(mic, currency)| NewActivity {
                    payee: None,
                    description: None,
                    id: Some(format!("buy-{mic}")),
                    account_id: account.id.clone(),
                    asset: Some(AssetResolutionInput {
                        symbol: Some("ABC".into()),
                        exchange_mic: Some(mic.into()),
                        instrument_type: Some("BOND".into()),
                        quote_ccy: Some(currency.into()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".into(),
                    subtype: None,
                    activity_date: "2024-01-15".into(),
                    quantity: Some(dec!(100)),
                    unit_price: Some(dec!(1)),
                    amount: Some(dec!(100)),
                    currency: currency.into(),
                    fee: None,
                    tax: None,
                    status: Some(ActivityStatus::Posted),
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".into()),
                    source_record_id: Some(format!("buy-{mic}")),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                })
                .collect();
            let result = if import {
                service
                    .prepare_activities_for_import(activities, &account)
                    .await
            } else {
                service
                    .prepare_activities_for_sync(activities, &account)
                    .await
            }
            .unwrap();

            assert!(result.errors.is_empty());
            assert_eq!(result.assets_created, 0);
            assert_eq!(result.prepared.len(), 2);
            for (prepared, mic) in result.prepared.iter().zip(["XTSE", "XNYS"]) {
                let expected_id = format!("bond-{mic}");
                assert_eq!(
                    prepared.activity.get_symbol_id(),
                    Some(expected_id.as_str())
                );
            }
            assert_eq!(asset_service.get_assets().unwrap().len(), 3);
        }
    }

    #[tokio::test]
    async fn sync_prepare_bond_cusip_reuses_holdings_isin_identity() {
        let canadian_isin = crate::utils::cusip::cusip_to_isin("135087D27", "CA");
        for (holding_exists, account_ccy, cusip, isin) in [
            (false, "USD", "912810TH1", "US912810TH14"),
            (true, "USD", "912810TH1", "US912810TH14"),
            (false, "CAD", "912810TH1", "US912810TH14"),
            (true, "CAD", "912810TH1", "US912810TH14"),
            (false, "USD", "135087D27", canadian_isin.as_str()),
            (true, "USD", "135087D27", canadian_isin.as_str()),
        ] {
            let account_service = Arc::new(MockAccountService::new());
            let asset_service = Arc::new(MockAssetService::new());
            let account = create_test_account("acc-usd", account_ccy);
            account_service.add_account(account.clone());
            if holding_exists {
                asset_service.add_asset(Asset {
                    id: "holding-bond".to_string(),
                    display_code: Some(isin.to_string()),
                    instrument_symbol: Some(isin.to_string()),
                    instrument_type: Some(InstrumentType::Bond),
                    instrument_key: Some(format!("BOND:{isin}")),
                    quote_ccy: "USD".to_string(),
                    kind: AssetKind::Investment,
                    ..Default::default()
                });
            }
            let activity_service = ActivityService::new(
                Arc::new(MockActivityRepository::new()),
                account_service,
                asset_service.clone(),
                Arc::new(MockFxService::new()),
                Arc::new(MockQuoteService),
            );
            let activity = NewActivity {
                payee: None,
                description: None,
                id: Some("bond-buy".to_string()),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some(cusip.to_string()),
                    instrument_type: Some("BOND".to_string()),
                    quote_ccy: None,
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(1000)),
                unit_price: Some(dec!(0.955)),
                currency: account_ccy.to_string(),
                fee: None,
                tax: None,
                amount: Some(dec!(955)),
                status: Some(ActivityStatus::Posted),
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("bond-buy".to_string()),
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            };

            for symbol in [cusip, isin, cusip] {
                let mut activity = activity.clone();
                let input = activity.asset.as_mut().unwrap();
                input.symbol = Some(symbol.to_string());
                input.exchange_mic = Some("XNAS".to_string());
                let result = activity_service
                    .prepare_activities_for_sync(vec![activity.clone()], &account)
                    .await
                    .expect("bond activity should prepare");
                assert!(result.errors.is_empty());
                assert_eq!(result.prepared.len(), 1);
                assert_eq!(result.prepared[0].activity.amount, Some(dec!(955)));
                assert_eq!(result.prepared[0].activity.unit_price, Some(dec!(0.955)));
                let asset_id = result.prepared[0].activity.get_symbol_id();
                let expected_id = if holding_exists {
                    "holding-bond".to_string()
                } else if cusip.starts_with("912") {
                    "created-US912810TH14".to_string()
                } else {
                    format!("created-{cusip}")
                };
                assert_eq!(asset_id, Some(expected_id.as_str()));
                let assets = asset_service.get_assets().unwrap();
                assert_eq!(assets.len(), 1);
                let stored_symbol = if !holding_exists && !cusip.starts_with("912") {
                    cusip
                } else {
                    isin
                };
                assert_eq!(
                    assets[0].instrument_key.as_deref(),
                    Some(format!("BOND:{stored_symbol}").as_str())
                );
            }
        }
    }

    /// Every prepared row links to `asset_id`, so a test can't pass with the
    /// asset created but the activities left unlinked.
    fn assert_linked_to(result: &PrepareActivitiesResult, asset_id: &str) {
        assert!(!result.prepared.is_empty());
        for prepared in &result.prepared {
            assert_eq!(prepared.activity.get_symbol_id(), Some(asset_id));
        }
    }

    fn broker_buy(account_id: &str, symbol: &str, currency: &str) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: account_id.to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some(symbol.to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-11-02".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(25)),
            amount: Some(dec!(250)),
            currency: currency.to_string(),
            fee: None,
            tax: None,
            status: Some(ActivityStatus::Posted),
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }
    }

    fn broker_sync_service(
        account: &Account,
        assets: Vec<Asset>,
    ) -> (ActivityService, Arc<MockAssetService>) {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(account.clone());
        let asset_service = Arc::new(MockAssetService::new());
        for asset in assets {
            asset_service.add_asset(asset);
        }
        let service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, asset_service)
    }

    fn oaa1_without_an_exchange(quote_ccy: &str) -> Asset {
        let mut asset = create_test_asset_with_instrument(
            "oaa1",
            "OAA1",
            None,
            Some(InstrumentType::Equity),
            quote_ccy,
        );
        asset.instrument_key = Some("EQUITY:OAA1".to_string());
        asset.quote_mode = QuoteMode::Market;
        asset
    }

    /// A ticker sync sees for the first time takes the listing the search found.
    #[tokio::test]
    async fn sync_files_a_new_ticker_on_the_searched_listing() {
        let account = create_test_account("acc-usd", "USD");
        let (service, asset_service) = broker_sync_service(&account, Vec::new());

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let assets = asset_service.get_assets().unwrap();
        assert_eq!(assets.len(), 1);
        assert_linked_to(&result, &assets[0].id);
        assert_eq!(
            assets[0].instrument_key.as_deref(),
            Some("EQUITY:OAA1@XSTU")
        );
    }

    #[tokio::test]
    async fn broker_activity_sync_passes_explicit_subtypes_to_new_asset_creation() {
        use crate::activities::{BROKER_SYMBOL_METADATA_KEY, BROKER_SYMBOL_TYPE_CODE_KEY};
        use crate::assets::BrokerInstrumentSubtype;

        let account = create_test_account("acc-usd", "USD");
        let (service, asset_service) = broker_sync_service(&account, Vec::new());
        let cases = [
            ("TSTETF", Some("et"), Some(BrokerInstrumentSubtype::Etf)),
            (
                "TSTCS",
                Some("cs"),
                Some(BrokerInstrumentSubtype::CommonStock),
            ),
            (
                "TSTADR",
                Some("ad"),
                Some(BrokerInstrumentSubtype::DepositaryReceipt),
            ),
            (
                "TSTCEF",
                Some("cef"),
                Some(BrokerInstrumentSubtype::ClosedEndFund),
            ),
            (
                "TSTPF",
                Some("ps"),
                Some(BrokerInstrumentSubtype::PreferredStock),
            ),
            ("TSTUNKNOWN", Some("other"), None),
            ("TSTUNTYPED", None, None),
        ];
        let mut activities = vec![broker_buy(&account.id, "TSTETF", "USD")];
        activities.extend(cases.iter().map(|(ticker, code, _)| {
            let mut activity = broker_buy(&account.id, ticker, "USD");
            activity.metadata = code.map(|code| {
                json!({ (BROKER_SYMBOL_METADATA_KEY): { (BROKER_SYMBOL_TYPE_CODE_KEY): code } })
                    .to_string()
            });
            activity
        }));

        let result = service
            .prepare_activities_for_sync(activities, &account)
            .await
            .unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let batches = asset_service.ensure_asset_input_batches.lock().unwrap();
        let specs = &batches[0];
        assert_eq!(specs.len(), cases.len());
        for (ticker, _, expected) in cases {
            let spec = specs
                .iter()
                .find(|spec| spec.instrument_symbol.as_deref() == Some(ticker))
                .unwrap();
            assert_eq!(
                spec.instrument_type,
                Some(InstrumentType::Equity),
                "{ticker}"
            );
            assert_eq!(spec.broker_instrument_subtype, expected, "{ticker}");
        }
    }

    /// Once a ticker is held without an exchange, sync doesn't search for one,
    /// whatever currency the asset or the activity is in. Clearing `OAA1` and
    /// leaving it priced in EUR must not bring back the Stuttgart listing.
    #[tokio::test]
    async fn sync_keeps_a_ticker_held_without_an_exchange_off_every_listing() {
        for (asset_ccy, activity_ccy, symbol) in [
            ("USD", "USD", "OAA1"),
            ("EUR", "USD", "OAA1"),
            ("USD", "EUR", "OAA1"),
            ("USD", "USD", "oaa1"),
        ] {
            let account = create_test_account("acc-fidelity", "USD");
            let (service, asset_service) =
                broker_sync_service(&account, vec![oaa1_without_an_exchange(asset_ccy)]);

            let result = service
                .prepare_activities_for_sync(
                    vec![broker_buy(&account.id, symbol, activity_ccy)],
                    &account,
                )
                .await
                .expect("sync preparation");

            let case = format!("{symbol} in {activity_ccy}, asset in {asset_ccy}");
            assert!(result.errors.is_empty(), "{case}: {:?}", result.errors);
            let assets = asset_service.get_assets().unwrap();
            assert_eq!(assets.len(), 1, "{case}: {assets:?}");
            assert_linked_to(&result, "oaa1");
            assert_eq!(assets[0].instrument_exchange_mic, None, "{case}");
            assert!(
                asset_service
                    .resolve_import_asset_input_batches
                    .lock()
                    .unwrap()
                    .is_empty(),
                "{case}: searched for a listing"
            );
        }
    }

    /// A failed read must not look like an empty portfolio: the search would
    /// run for a ticker kept without an exchange and could file it on a listing.
    #[tokio::test]
    async fn sync_stops_when_the_asset_list_cannot_be_read() {
        let account = create_test_account("acc-fidelity", "USD");
        let (service, asset_service) =
            broker_sync_service(&account, vec![oaa1_without_an_exchange("EUR")]);
        *asset_service.get_assets_error.lock().unwrap() = Some("database is locked".to_string());

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await;

        assert!(result.is_err());
        assert!(asset_service
            .resolve_import_asset_input_batches
            .lock()
            .unwrap()
            .is_empty());
    }

    /// A blank exchange is no exchange.
    #[tokio::test]
    async fn sync_treats_a_blank_exchange_as_no_exchange() {
        let account = create_test_account("acc-fidelity", "USD");
        let mut asset = oaa1_without_an_exchange("USD");
        asset.instrument_exchange_mic = Some("  ".to_string());
        let (service, asset_service) = broker_sync_service(&account, vec![asset]);

        service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await
            .expect("sync preparation");

        assert!(asset_service
            .resolve_import_asset_input_batches
            .lock()
            .unwrap()
            .is_empty());
    }

    /// A bare asset next to a listed one must not take over the listed holding:
    /// its activities stay on the listing and keep their market price.
    #[tokio::test]
    async fn sync_keeps_activities_on_a_listing_that_has_a_bare_twin() {
        let account = create_test_account("acc-eur", "EUR");
        let mut listed = create_test_asset_with_instrument(
            "oaa1-xstu",
            "OAA1",
            Some("XSTU"),
            Some(InstrumentType::Equity),
            "EUR",
        );
        listed.instrument_key = Some("EQUITY:OAA1@XSTU".to_string());
        listed.quote_mode = QuoteMode::Market;
        let (service, asset_service) =
            broker_sync_service(&account, vec![listed, oaa1_without_an_exchange("EUR")]);

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "EUR")], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_linked_to(&result, "oaa1-xstu");
        assert_eq!(asset_service.get_assets().unwrap().len(), 2);
    }

    /// Turning automatic updates off doesn't bring the search back. `OAA1` was
    /// filed on Stuttgart in EUR, set to manual pricing, then cleared: the next
    /// sync must not add a second asset on that listing.
    #[tokio::test]
    async fn sync_keeps_a_manually_priced_ticker_held_without_an_exchange_off_every_listing() {
        let account = create_test_account("acc-fidelity", "USD");
        let mut manual = oaa1_without_an_exchange("EUR");
        manual.quote_mode = QuoteMode::Manual;
        let (service, asset_service) = broker_sync_service(&account, vec![manual]);

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let assets = asset_service.get_assets().unwrap();
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_linked_to(&result, "oaa1");
        assert_eq!(assets[0].instrument_exchange_mic, None);
        assert!(
            asset_service
                .resolve_import_asset_input_batches
                .lock()
                .unwrap()
                .is_empty(),
            "searched for a listing"
        );
    }

    /// An exchange the broker sends is a fact, not a guess.
    #[tokio::test]
    async fn sync_uses_an_exchange_the_broker_sends_for_a_ticker_held_without_one() {
        let account = create_test_account("acc-fidelity", "USD");
        let (service, asset_service) =
            broker_sync_service(&account, vec![oaa1_without_an_exchange("USD")]);
        let mut buy = broker_buy(&account.id, "OAA1", "USD");
        buy.asset.as_mut().unwrap().exchange_mic = Some("XNAS".to_string());

        let result = service
            .prepare_activities_for_sync(vec![buy], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let assets = asset_service.get_assets().unwrap();
        assert!(
            assets
                .iter()
                .any(|asset| asset.instrument_key.as_deref() == Some("EQUITY:OAA1@XNAS")),
            "{assets:?}"
        );
    }

    /// Only a security held without an exchange settles the ticker: a crypto
    /// asset that happens to share the code says nothing about the listing.
    #[tokio::test]
    async fn sync_still_searches_when_only_another_kind_of_asset_shares_the_ticker() {
        let account = create_test_account("acc-usd", "USD");
        let mut crypto = create_test_asset_with_instrument(
            "oaa1-crypto",
            "OAA1",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        );
        crypto.instrument_key = Some("CRYPTO:OAA1/USD".to_string());
        let (service, asset_service) = broker_sync_service(&account, vec![crypto]);

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let assets = asset_service.get_assets().unwrap();
        assert!(
            assets
                .iter()
                .any(|asset| asset.instrument_key.as_deref() == Some("EQUITY:OAA1@XSTU")),
            "{assets:?}"
        );
    }

    /// One venue decision per symbol: activities of one ticker in different
    /// currencies land on one asset.
    #[tokio::test]
    async fn sync_files_a_ticker_traded_in_two_currencies_on_one_asset() {
        let account = create_test_account("acc-cad", "CAD");
        let (service, asset_service) = broker_sync_service(&account, Vec::new());

        let result = service
            .prepare_activities_for_sync(
                vec![
                    broker_buy(&account.id, "OAA1", "USD"),
                    broker_buy(&account.id, "OAA1", "CAD"),
                ],
                &account,
            )
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let assets = asset_service.get_assets().unwrap();
        assert_eq!(assets.len(), 1, "{assets:?}");
        assert_linked_to(&result, &assets[0].id);
        assert_eq!(
            assets[0].instrument_key.as_deref(),
            Some("EQUITY:OAA1@XSTU")
        );
    }

    /// An asset already filed under the searched listing keeps its activities,
    /// so a holding is not split across two assets; the user moves it by
    /// clearing the asset's exchange.
    #[tokio::test]
    async fn sync_keeps_using_an_asset_already_on_the_searched_listing() {
        let account = create_test_account("acc-fidelity", "USD");
        let mut existing = create_test_asset_with_instrument(
            "oaa1-xstu",
            "OAA1",
            Some("XSTU"),
            Some(InstrumentType::Equity),
            "EUR",
        );
        existing.instrument_key = Some("EQUITY:OAA1@XSTU".to_string());
        let (service, asset_service) = broker_sync_service(&account, vec![existing]);

        let result = service
            .prepare_activities_for_sync(vec![broker_buy(&account.id, "OAA1", "USD")], &account)
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.prepared[0].activity.get_symbol_id(),
            Some("oaa1-xstu")
        );
        assert_eq!(asset_service.get_assets().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sync_prepare_mixed_bond_identifiers_in_one_batch_links_both_activities() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let account = create_test_account("acc-bonds", "USD");
        account_service.add_account(account.clone());
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let isin = crate::utils::cusip::cusip_to_isin("135087D27", "CA");
        let make_activity = |symbol: &str| NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: account.id.clone(),
            asset: Some(AssetResolutionInput {
                symbol: Some(symbol.to_string()),
                instrument_type: Some("BOND".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(100)),
            unit_price: Some(dec!(1)),
            amount: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            status: Some(ActivityStatus::Posted),
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service
            .prepare_activities_for_sync(
                vec![make_activity("135087D27"), make_activity(&isin)],
                &account,
            )
            .await
            .unwrap();
        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 2);
        let first_id = result.prepared[0].activity.get_symbol_id().unwrap();
        assert_eq!(result.prepared[1].activity.get_symbol_id(), Some(first_id));
        assert_eq!(asset_service.get_assets().unwrap().len(), 1);
        assert_eq!(
            asset_service.get_assets().unwrap()[0]
                .instrument_key
                .as_deref(),
            Some(format!("BOND:{isin}").as_str())
        );
    }

    #[tokio::test]
    async fn manual_bond_activity_reuses_existing_cusip_by_isin() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        account_service.add_account(create_test_account("acc-bonds", "USD"));
        let cusip = "037833EZ9";
        let isin = crate::utils::cusip::cusip_to_isin(cusip, "US");
        let asset = create_test_asset_with_instrument(
            "existing-bond",
            cusip,
            None,
            Some(InstrumentType::Bond),
            "USD",
        );
        asset_service.add_asset(asset);
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("bond-buy".to_string()),
                account_id: "acc-bonds".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some(isin),
                    instrument_type: Some("BOND".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(100)),
                unit_price: Some(dec!(0.98)),
                amount: Some(dec!(98)),
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .unwrap();

        assert_eq!(created.asset_id.as_deref(), Some("existing-bond"));
        assert_eq!(asset_service.get_assets().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sync_prepare_cross_quote_mini_option_derives_in_activity_currency() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let account = create_test_account("acc-cad", "CAD");
        account_service.add_account(account.clone());
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("sync-mini-buy".to_string()),
                    account_id: "acc-cad".to_string(),
                    asset: Some(AssetResolutionInput {
                        symbol: Some("XSP  240119C00500000".to_string()),
                        quote_ccy: Some("USD".to_string()),
                        instrument_type: Some("OPTION".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(2)),
                    unit_price: Some(dec!(7)),
                    currency: "CAD".to_string(),
                    fee: Some(dec!(1)),
                    tax: None,
                    amount: None,
                    status: Some(ActivityStatus::Posted),
                    notes: None,
                    fx_rate: None,
                    metadata: Some(r#"{"contract_multiplier": 10}"#.to_string()),
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("sync-mini-buy".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.prepared[0].activity.amount, Some(dec!(141)));
        let asset_id = result.prepared[0]
            .resolved_asset_id
            .as_deref()
            .expect("asset resolved");
        assert_eq!(
            asset_service
                .get_asset_by_id(asset_id)
                .expect("created asset")
                .contract_multiplier(),
            dec!(10)
        );
    }

    #[tokio::test]
    async fn gross_matching_trade_total_is_converted_to_final_unflagged() {
        // A total equal to qty x price is the pre-fee number from a
        // gross-reporting source; the writer converts it to final exactly
        // like the migration instead of storing it short by the fee.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let account = create_test_account("acc-usd", "USD");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("sync-gross-buy".to_string()),
                    account_id: "acc-usd".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("AAPL".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(10)),
                    unit_price: Some(dec!(99.71)),
                    currency: "USD".to_string(),
                    fee: Some(dec!(4.90)),
                    tax: None,
                    amount: Some(dec!(997.10)), // exactly qty x price
                    status: Some(ActivityStatus::Posted),
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("sync-gross-buy".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation");

        assert!(result.errors.is_empty());
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.amount, Some(dec!(1002.00)));
        assert_ne!(prepared.needs_review, Some(true));
    }

    #[tokio::test]
    async fn creating_charge_with_zero_amount_derives_from_charge_column() {
        // Legacy import shape: FEE rows carry amount=0 with the value in fee.
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let mut fee = create_test_cash_create("fee-zero-amount", "acc-usd", "FEE", "USD");
        fee.amount = Some(Decimal::ZERO);
        fee.fee = Some(dec!(15));

        let created = activity_service
            .create_activity(fee)
            .await
            .expect("zero-amount charge should be created");
        assert_eq!(created.amount, Some(dec!(15)));
    }

    #[tokio::test]
    async fn economics_edit_replacing_custom_total_flags_review() {
        // A fee-only patch that omits the amount recalculates the total; when
        // that replaces a deliberate custom total, the change must surface.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-custom-econ", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(1));
        existing.amount = Some(dec!(25)); // custom: matches neither gross nor final
        existing.needs_review = false;
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-custom-econ".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(Some(dec!(2))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("economics edit must succeed");

        assert_eq!(updated.amount, Some(dec!(22)));
        assert!(updated.needs_review);
    }

    #[tokio::test]
    async fn economics_edit_replacing_calculated_total_stays_unflagged() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-calc-econ", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(1));
        existing.amount = Some(dec!(21)); // exactly the calculated final
        existing.needs_review = false;
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-calc-econ".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(Some(dec!(2))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("economics edit must succeed");

        assert_eq!(updated.amount, Some(dec!(22)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn attested_update_preserves_gross_matching_total_verbatim() {
        // Form saves always attest; a re-sent fee-waived total that equals
        // the derived gross must never be gross-converted on an update.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-fee-waived", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(10));
        existing.unit_price = Some(dec!(50));
        existing.fee = Some(dec!(5));
        existing.amount = Some(dec!(500)); // == gross; fee billed separately
        existing.needs_review = false;
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-fee-waived".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-02-20".to_string(), // date-only change
                quantity: Some(Some(dec!(10))),
                unit_price: Some(Some(dec!(50))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(5))),
                tax: None,
                amount: Some(Some(dec!(500))),
                status: None,
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("date-only edit must succeed");

        assert_eq!(updated.amount, Some(dec!(500)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn unrelated_edit_keeps_reviewed_custom_total_cleared() {
        // A patch that touches neither the total nor its economics must not
        // resurrect the review flag on an already-reviewed custom total.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-reviewed", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(1));
        existing.amount = Some(dec!(25)); // custom: matches neither gross nor final
        existing.needs_review = false;
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-reviewed".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(10))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(1))),
                tax: None,
                amount: Some(Some(dec!(25))),
                status: None,
                needs_review: None,
                notes: Some(Some("corrected note".to_string())),
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("notes-only edit must succeed");

        assert!(!updated.needs_review);
        assert_eq!(updated.amount, Some(dec!(25)));
    }

    /// A service with one account ("acc-final") and the given assets, for
    /// final-total tests.
    fn final_total_service(
        account_currency: &str,
        assets: Vec<Asset>,
        existing: Option<Activity>,
    ) -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-final", account_currency));
        for asset in assets {
            asset_service.add_asset(asset);
        }
        if let Some(existing) = existing {
            activity_repository.add_activity(existing);
        }
        ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    /// A BUY of a fund priced to six decimals: 2,282 × 22.526204 is
    /// 51,404.797528, which the broker's statement books as 51,404.80.
    fn statement_buy(id: &str, amount: Option<Decimal>, fee: Decimal) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: Some(id.to_string()),
            account_id: "acc-final".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("FUND".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(2282)),
            unit_price: Some(dec!(22.526204)),
            currency: "USD".to_string(),
            fee: Some(fee),
            tax: None,
            amount,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: Some(format!("{id}-key")),
            import_run_id: None,
        }
    }

    #[tokio::test]
    async fn supplied_total_within_half_a_cent_is_stored_as_given() {
        // The statement's 51,404.80 is the cash that moved. Replacing it with
        // the exact 51,404.797528 left accounts cents off after enough trades
        // (#889), whether the total was typed (attested) or imported.
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);

        let mut typed = statement_buy("buy-typed", Some(dec!(51404.80)), dec!(0));
        typed.needs_review = Some(false);
        let created = activity_service
            .create_activity(typed)
            .await
            .expect("typed total should be created");
        assert_eq!(created.amount, Some(dec!(51404.80)));
        assert!(!created.needs_review);

        let created = activity_service
            .create_activity(statement_buy("buy-imported", Some(dec!(51404.80)), dec!(0)))
            .await
            .expect("imported total should be created");
        assert_eq!(created.amount, Some(dec!(51404.80)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn gross_matching_total_adds_charges_to_the_supplied_gross() {
        // A source that reports the pre-fee 51,404.80 gets the 9.99 fee added
        // to that number, not to the exact 51,404.797528.
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);

        let created = activity_service
            .create_activity(statement_buy("buy-gross", Some(dec!(51404.80)), dec!(9.99)))
            .await
            .expect("gross total should be created");

        assert_eq!(created.amount, Some(dec!(51414.79)));
        assert!(!created.needs_review);
    }

    #[tokio::test]
    async fn editing_to_a_supplied_total_within_half_a_cent_stores_it_as_given() {
        let mut existing = create_stored_activity("buy-edit", "acc-final", Some("FUND"));
        existing.quantity = Some(dec!(2282));
        existing.unit_price = Some(dec!(22.526204));
        existing.fee = Some(dec!(0));
        existing.amount = Some(dec!(51404.797528));
        existing.needs_review = false;
        let activity_service = final_total_service(
            "USD",
            vec![create_test_asset("FUND", "USD")],
            Some(existing),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-edit".to_string(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("FUND".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2282))),
                unit_price: Some(Some(dec!(22.526204))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(Some(dec!(51404.80))),
                status: None,
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("edit with a statement total should succeed");

        assert_eq!(updated.amount, Some(dec!(51404.80)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn calculated_total_rounds_the_trade_value_to_the_currency_unit() {
        // (currency, quantity, price, fee, final total). The trade value is
        // rounded half away from zero, then charges are added as entered.
        let cases = [
            ("USD", dec!(2282), dec!(22.526204), dec!(0), dec!(51404.80)),
            (
                "USD",
                dec!(2282),
                dec!(22.526204),
                dec!(1.0034),
                dec!(51405.8034),
            ),
            ("USD", dec!(1), dec!(10.005), dec!(0), dec!(10.01)),
            ("JPY", dec!(3), dec!(1234.5678), dec!(0), dec!(3704)),
            ("KWD", dec!(7), dec!(1.23456), dec!(0), dec!(8.642)),
        ];
        for (currency, quantity, price, fee, expected) in cases {
            let activity_service =
                final_total_service(currency, vec![create_test_asset("FUND", currency)], None);
            let mut buy = statement_buy("buy-calculated", None, fee);
            buy.currency = currency.to_string();
            buy.quantity = Some(quantity);
            buy.unit_price = Some(price);

            let created = activity_service
                .create_activity(buy)
                .await
                .expect("calculated total should be created");

            assert_eq!(
                created.amount,
                Some(expected),
                "{currency} {quantity} × {price} + {fee}"
            );
            assert!(!created.needs_review);
        }
    }

    #[tokio::test]
    async fn calculated_crypto_total_stays_exact() {
        // Exchanges settle crypto trades past the cent (Binance USDT to 8
        // places, Kraken USD to 4), so the derived total is not rounded.
        let crypto = create_test_asset_with_instrument(
            "FUND",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        );
        let activity_service = final_total_service("USD", vec![crypto], None);
        let mut buy = statement_buy("buy-crypto", None, dec!(0));
        buy.quantity = Some(dec!(0.00123));
        buy.unit_price = Some(dec!(61234.56));

        let created = activity_service
            .create_activity(buy)
            .await
            .expect("crypto trade should be created");

        assert_eq!(created.amount, Some(dec!(75.3185088)));
    }

    #[tokio::test]
    async fn calculated_total_never_rounds_to_zero() {
        // A zero total on a buy means units received for free, so a value
        // smaller than half a cent stays exact instead.
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
        let mut buy = statement_buy("buy-tiny", None, dec!(0));
        buy.quantity = Some(dec!(0.001));
        buy.unit_price = Some(dec!(4));

        let created = activity_service
            .create_activity(buy)
            .await
            .expect("tiny trade should be created");

        assert_eq!(created.amount, Some(dec!(0.004)));
    }

    /// A bonus or demerger allotment: three units at no cost.
    fn free_buy(id: &str) -> NewActivity {
        let mut buy = statement_buy(id, None, dec!(0));
        buy.quantity = Some(dec!(3));
        buy.unit_price = Some(dec!(0));
        buy
    }

    /// #2406: a zero-price BUY with no charges was saved as a draft without a
    /// total, so its units never counted. Units received for free cost zero.
    #[tokio::test]
    async fn free_buy_import_posts_with_zero_total() {
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
        let account = create_test_account("acc-final", "USD");

        let result = activity_service
            .prepare_activities_for_import(vec![free_buy("free-import")], &account)
            .await
            .expect("import preparation should succeed");

        assert!(result.errors.is_empty());
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.amount, Some(dec!(0)));
        assert_ne!(prepared.status, Some(ActivityStatus::Draft));
        assert_ne!(prepared.needs_review, Some(true));
    }

    #[tokio::test]
    async fn free_buy_save_posts_with_zero_total() {
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);

        let created = activity_service
            .create_activity(free_buy("free-save"))
            .await
            .expect("a free allotment should save");

        assert_eq!(created.amount, Some(dec!(0)));
        assert_eq!(created.status, ActivityStatus::Posted);
    }

    /// A zero price with a charge, or from a broker sync that sends zero for a
    /// price it does not report (#1546), is still a missing price for review.
    #[tokio::test]
    async fn zero_price_buy_with_charges_or_from_sync_stays_for_review() {
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
        let account = create_test_account("acc-final", "USD");
        let mut with_fee = free_buy("free-with-fee");
        with_fee.fee = Some(dec!(1));

        let imported = activity_service
            .prepare_activities_for_import(vec![with_fee], &account)
            .await
            .expect("import preparation should succeed");
        let synced = activity_service
            .prepare_activities_for_sync(vec![free_buy("free-sync")], &account)
            .await
            .expect("sync preparation should succeed");

        for result in [imported, synced] {
            let prepared = &result.prepared[0].activity;
            assert_eq!(prepared.amount, None);
            assert_eq!(prepared.status, Some(ActivityStatus::Draft));
            assert_eq!(prepared.needs_review, Some(true));
        }
    }

    /// The service over one stored BUY of FUND, and the update that edits it.
    fn free_buy_edit(stored: Activity) -> (ActivityService, ActivityUpdate) {
        let update = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: stored.id.clone(),
            account_id: "acc-final".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("FUND".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Some(dec!(3))),
            unit_price: Some(Some(dec!(0))),
            currency: "USD".to_string(),
            fee: Some(Some(dec!(0))),
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        };
        let service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], Some(stored));
        (service, update)
    }

    /// Editing a paid BUY down to a zero price recalculates its total to zero
    /// instead of keeping the old one.
    #[tokio::test]
    async fn free_buy_edit_recalculates_zero_total() {
        let mut stored = create_stored_activity("paid-buy", "acc-final", Some("FUND"));
        stored.quantity = Some(dec!(3));
        stored.unit_price = Some(dec!(10));
        stored.amount = Some(dec!(30));
        let (service, update) = free_buy_edit(stored);

        let updated = service
            .update_activity(update)
            .await
            .expect("the edit should save");

        assert_eq!(updated.amount, Some(dec!(0)));
        assert_eq!(updated.status, ActivityStatus::Posted);
    }

    /// A free allotment an older import left as a draft without a total posts
    /// when the user approves it, with the calculated zero total.
    #[tokio::test]
    async fn approving_a_free_buy_draft_posts_it_with_zero_total() {
        let mut stored = create_stored_activity("free-draft", "acc-final", Some("FUND"));
        stored.quantity = Some(dec!(3));
        stored.unit_price = Some(dec!(0));
        stored.amount = None;
        stored.status = ActivityStatus::Draft;
        stored.needs_review = true;
        let (service, mut update) = free_buy_edit(stored);
        update.status = Some(ActivityStatus::Posted);
        update.needs_review = Some(false);

        let updated = service
            .update_activity(update)
            .await
            .expect("approving the draft should save");

        assert_eq!(updated.amount, Some(dec!(0)));
        assert_eq!(updated.status, ActivityStatus::Posted);
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn reinvested_dividend_rounds_its_calculated_value() {
        let activity_service =
            final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
        let mut drip = statement_buy("drip-calculated", None, dec!(0));
        drip.activity_type = "DIVIDEND".to_string();
        drip.subtype = Some("DRIP".to_string());
        drip.fee = None;
        drip.quantity = Some(dec!(0.5));
        drip.unit_price = Some(dec!(40.12345));

        let created = activity_service
            .create_activity(drip)
            .await
            .expect("reinvested dividend should be created");

        assert_eq!(created.amount, Some(dec!(20.06)));
    }

    #[tokio::test]
    async fn economics_edit_rounds_the_recalculated_total_without_flagging() {
        // A total saved unrounded before this change is the app's own
        // calculation, not a custom one: an edit that changes the quantity
        // recalculates it, rounded, without asking for review.
        let mut existing = create_stored_activity("buy-legacy", "acc-final", Some("FUND"));
        existing.quantity = Some(dec!(2282));
        existing.unit_price = Some(dec!(22.526204));
        existing.fee = Some(dec!(0));
        existing.amount = Some(dec!(51404.797528));
        existing.needs_review = false;
        let activity_service = final_total_service(
            "USD",
            vec![create_test_asset("FUND", "USD")],
            Some(existing),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-legacy".to_string(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("FUND".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2283))),
                unit_price: Some(Some(dec!(22.526204))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("quantity edit should succeed");

        // 2,283 × 22.526204 = 51,427.323732
        assert_eq!(updated.amount, Some(dec!(51427.32)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn imported_trades_without_a_total_round_unless_crypto() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-final", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-fund",
            "FUND",
            None,
            Some(InstrumentType::Equity),
            "USD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-btc",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let row = |line: i32, asset_id: &str, symbol: &str, quantity, unit_price| ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-07-15".to_string(),
            symbol: symbol.to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(quantity),
            unit_price: Some(unit_price),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: None,
            comment: None,
            account_id: Some("acc-final".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(line),
            fx_rate: None,
            subtype: None,
            asset_id: Some(asset_id.to_string()),
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![
                row(1, "asset-fund", "FUND", dec!(2282), dec!(22.526204)),
                row(2, "asset-btc", "BTC", dec!(0.00123), dec!(61234.56)),
            ])
            .await
            .expect("import should succeed");
        assert_eq!(result.summary.imported, 2);

        let stored = activity_repository
            .get_activities()
            .expect("imported activities should be stored");
        let amount_of = |asset_id: &str| {
            stored
                .iter()
                .find(|activity| activity.asset_id.as_deref() == Some(asset_id))
                .and_then(|activity| activity.amount)
        };
        assert_eq!(amount_of("asset-fund"), Some(dec!(51404.80)));
        assert_eq!(amount_of("asset-btc"), Some(dec!(75.3185088)));
    }

    #[tokio::test]
    async fn sell_rounding_never_flips_its_direction() {
        // (price, fee, stored total, booked cash). Rounding 10.004 to 10.00
        // would turn 0.003 of proceeds into a 0.001 debit, and 10.006 to 10.01
        // a 0.003 debit into proceeds. Readers take the direction from the
        // exact value, so the exact value is kept whenever rounding would
        // flip it.
        let cases = [
            (dec!(10.004), dec!(10.001), dec!(0.003), dec!(0.003)),
            (dec!(10.006), dec!(10.009), dec!(0.003), dec!(-0.003)),
            (dec!(10.006), dec!(5), dec!(5.01), dec!(5.01)),
        ];
        for (price, fee, stored, booked) in cases {
            let activity_service =
                final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
            let mut sell = statement_buy("sell-near-zero", None, fee);
            sell.activity_type = "SELL".to_string();
            sell.quantity = Some(dec!(1));
            sell.unit_price = Some(price);

            let created = activity_service
                .create_activity(sell)
                .await
                .expect("sell should be created");

            assert_eq!(created.amount, Some(stored), "{price} - {fee}");
            let cash = crate::portfolio::economic_events::ActivityEconomicsResolver::resolve_cash(
                &created,
                Decimal::ONE,
            );
            assert_eq!(cash.signed_cash_effect, Some(booked), "{price} - {fee}");
        }
    }

    #[tokio::test]
    async fn gross_conversion_never_flips_a_sell() {
        // (price, fee, supplied pre-fee total, stored total, booked cash). An
        // import's rounded pre-fee 10.00 for an exact 10.004 would turn 0.003
        // of proceeds into a 0.001 debit; 10.01 for 10.006 would turn a 0.003
        // debit into proceeds. The exact value is kept instead.
        let cases = [
            (
                dec!(10.004),
                dec!(10.001),
                dec!(10.00),
                dec!(0.003),
                dec!(0.003),
            ),
            (
                dec!(10.006),
                dec!(10.009),
                dec!(10.01),
                dec!(0.003),
                dec!(-0.003),
            ),
        ];
        for (price, fee, supplied, stored, booked) in cases {
            let activity_service =
                final_total_service("USD", vec![create_test_asset("FUND", "USD")], None);
            let mut sell = statement_buy("sell-gross", Some(supplied), fee);
            sell.activity_type = "SELL".to_string();
            sell.quantity = Some(dec!(1));
            sell.unit_price = Some(price);

            let created = activity_service
                .create_activity(sell)
                .await
                .expect("imported sell should be created");

            assert_eq!(created.amount, Some(stored), "{supplied} - {fee}");
            let cash = crate::portfolio::economic_events::ActivityEconomicsResolver::resolve_cash(
                &created,
                Decimal::ONE,
            );
            assert_eq!(cash.signed_cash_effect, Some(booked), "{supplied} - {fee}");
        }
    }

    #[tokio::test]
    async fn blank_currency_rounds_in_the_assets_currency_on_create_and_edit() {
        // A blank activity currency is filled from the asset (JPY here), so
        // 3 × 1,234.5678 rounds to whole yen on both paths, and the edit is
        // not flagged for review.
        let activity_service =
            final_total_service("JPY", vec![create_test_asset("FUND", "JPY")], None);
        let mut buy = statement_buy("buy-blank-currency", None, dec!(0));
        buy.currency = String::new();
        buy.quantity = Some(dec!(3));
        buy.unit_price = Some(dec!(1234.5678));

        let created = activity_service
            .create_activity(buy)
            .await
            .expect("trade with a blank currency should be created");
        assert_eq!(created.currency, "JPY");
        assert_eq!(created.amount, Some(dec!(3704)));

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: created.id.clone(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("FUND".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(3))),
                unit_price: Some(Some(dec!(1234.5678))),
                currency: String::new(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("edit with a blank currency should succeed");

        assert_eq!(updated.currency, "JPY");
        assert_eq!(updated.amount, Some(dec!(3704)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn blank_currency_edit_to_a_bare_symbol_rounds_in_that_assets_currency() {
        // The patch names an existing JPY asset by symbol with no quote
        // currency and a blank activity currency. The save fills JPY in from
        // that asset, so the total rounds to whole yen, not the old row's
        // cents.
        let mut existing = create_stored_activity("buy-to-jpy", "acc-final", Some("FUND"));
        existing.quantity = Some(dec!(10));
        existing.unit_price = Some(dec!(20));
        existing.fee = Some(dec!(0));
        existing.amount = Some(dec!(200));
        let activity_service = final_total_service(
            "USD",
            vec![
                create_test_asset("FUND", "USD"),
                create_test_asset_with_instrument(
                    "asset-jfund",
                    "JFUND",
                    None,
                    Some(InstrumentType::Equity),
                    "JPY",
                ),
            ],
            Some(existing),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-to-jpy".to_string(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("JFUND".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(3))),
                unit_price: Some(Some(dec!(1234.5678))),
                currency: String::new(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("edit to a JPY asset should succeed");

        assert_eq!(updated.currency, "JPY");
        assert_eq!(updated.amount, Some(dec!(3704)));
    }

    #[tokio::test]
    async fn pence_totals_round_the_same_on_create_and_edit() {
        // 3 × 1,234.5678 GBp is £37.037034. A create normalizes to GBP before
        // deriving; an edit derives in pence first. Both store £37.04, and
        // the edit's whole-pence total is not flagged for review.
        let activity_service =
            final_total_service("GBP", vec![create_test_asset("FUND", "GBP")], None);
        let mut buy = statement_buy("buy-pence", None, dec!(0));
        buy.currency = "GBp".to_string();
        buy.quantity = Some(dec!(3));
        buy.unit_price = Some(dec!(1234.5678));

        let created = activity_service
            .create_activity(buy)
            .await
            .expect("pence trade should be created");
        assert_eq!(created.currency, "GBP");
        assert_eq!(created.amount, Some(dec!(37.04)));

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: created.id.clone(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("FUND".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(3))),
                unit_price: Some(Some(dec!(1234.5678))),
                currency: "GBp".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("pence edit should succeed");

        assert_eq!(updated.currency, "GBP");
        assert_eq!(updated.amount, Some(dec!(37.04)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn editing_to_a_bare_crypto_symbol_keeps_the_total_exact() {
        // The patch names BTC-USD with no instrument type; the save path
        // infers crypto from the pair, so the recalculated total must not be
        // rounded to cents first.
        let mut existing = create_stored_activity("buy-to-crypto", "acc-final", Some("FUND"));
        existing.quantity = Some(dec!(10));
        existing.unit_price = Some(dec!(20));
        existing.fee = Some(dec!(0));
        existing.amount = Some(dec!(200));
        let activity_service = final_total_service(
            "USD",
            vec![create_test_asset("FUND", "USD")],
            Some(existing),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-to-crypto".to_string(),
                account_id: "acc-final".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("BTC-USD".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(0.00123))),
                unit_price: Some(Some(dec!(61234.56))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("edit to a crypto pair should succeed");

        assert_eq!(updated.amount, Some(dec!(75.3185088)));
    }

    #[tokio::test]
    async fn editing_trade_to_unresolved_option_symbol_uses_patch_multiplier() {
        // Replacing an equity trade's asset with a not-yet-resolved option
        // symbol must derive the total from the patch's instrument facts, not
        // from the equity being replaced.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("buy-to-option", "acc-usd", Some("AAPL"));
        existing.quantity = Some(dec!(2));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(0));
        existing.amount = Some(dec!(20));
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "buy-to-option".to_string(),
                account_id: "acc-usd".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("AAPL260116C00200000".to_string()),
                    instrument_type: Some("OPTION".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Some(dec!(2))),
                unit_price: Some(Some(dec!(10))),
                currency: "USD".to_string(),
                fee: Some(Some(dec!(0))),
                tax: None,
                amount: Some(None),
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("asset replacement with recalculated amount");

        // 2 contracts x 10 x 100 multiplier, not 2 x 10 x 1.
        assert_eq!(updated.amount, Some(dec!(2000)));
        assert!(!updated.needs_review);
    }

    /// Saves a grid edit of a stored BUY of 1 at 10: the grid sends the row's
    /// stored asset id next to the symbol in the cell.
    async fn save_grid_symbol_edit(
        stored_asset: Asset,
        stored_amount: Decimal,
        asset: AssetResolutionInput,
    ) -> Activity {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let mut existing =
            create_stored_activity("grid-row", "acc-usd", Some(stored_asset.id.as_str()));
        asset_service.add_asset(stored_asset);
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(10));
        existing.fee = Some(dec!(0));
        existing.amount = Some(stored_amount);
        activity_repository.add_activity(existing);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![ActivityUpdate {
                    description: None,
                    unlink_transfer_pair_id: None,
                    split_review: None,
                    id: "grid-row".to_string(),
                    account_id: "acc-usd".to_string(),
                    asset: Some(asset),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(Some(dec!(1))),
                    unit_price: Some(Some(dec!(10))),
                    currency: "USD".to_string(),
                    fee: Some(Some(dec!(0))),
                    tax: None,
                    amount: None,
                    status: None,
                    needs_review: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                }],
                delete_ids: vec![],
            })
            .await
            .expect("bulk mutation reports row errors");
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        result.updated.into_iter().next().expect("updated row")
    }

    #[tokio::test]
    async fn grid_edit_to_unheld_option_with_stored_id_uses_option_multiplier() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-aapl",
                "AAPL",
                Some("XNAS"),
                Some(InstrumentType::Equity),
                "USD",
            ),
            dec!(10),
            AssetResolutionInput {
                id: Some("asset-aapl".to_string()),
                symbol: Some("AAPL260619C00150000".to_string()),
                instrument_type: Some("OPTION".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-aapl"));
        assert_eq!(updated.amount, Some(dec!(1000)));
    }

    #[tokio::test]
    async fn grid_edit_from_option_to_unheld_equity_with_stored_id_drops_multiplier() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-opt",
                "AAPL260619C00150000",
                None,
                Some(InstrumentType::Option),
                "USD",
            ),
            dec!(1000),
            AssetResolutionInput {
                id: Some("asset-opt".to_string()),
                symbol: Some("AAPL".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                name: Some("Apple Inc.".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-opt"));
        assert_eq!(updated.amount, Some(dec!(10)));
    }

    #[tokio::test]
    async fn grid_edit_naming_stored_asset_by_pair_keeps_custom_total() {
        // `BTC-USD` is how the stored `BTC` asset is looked up, so the row keeps
        // its asset and its custom total.
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-btc",
                "BTC",
                None,
                Some(InstrumentType::Crypto),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-btc".to_string()),
                symbol: Some("BTC-USD".to_string()),
                instrument_type: Some("CRYPTO".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(updated.asset_id.as_deref(), Some("asset-btc"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_bare_crypto_pair_change_moves_asset_and_keeps_custom_total() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-btc",
                "BTC",
                None,
                Some(InstrumentType::Crypto),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                symbol: Some("BTC-EUR".to_string()),
                instrument_type: Some("CRYPTO".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-btc"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_between_options_uses_inferred_or_normalized_type() {
        for instrument_type in [None, Some(" OPTION ")] {
            let updated = save_grid_symbol_edit(
                create_test_asset_with_instrument(
                    "asset-opt",
                    "AAPL260619C00150000",
                    None,
                    Some(InstrumentType::Option),
                    "USD",
                ),
                dec!(1000),
                AssetResolutionInput {
                    id: Some("asset-opt".to_string()),
                    symbol: Some("AAPL260619C00160000".to_string()),
                    instrument_type: instrument_type.map(str::to_string),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                },
            )
            .await;

            assert_ne!(updated.asset_id.as_deref(), Some("asset-opt"));
            assert_eq!(updated.amount, Some(dec!(1000)));
            assert!(!updated.needs_review);
        }
    }

    #[tokio::test]
    async fn grid_edit_bond_alias_keeps_custom_total() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-bond",
                "US037833EZ91",
                None,
                Some(InstrumentType::Bond),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-bond".to_string()),
                symbol: Some("037833EZ9".to_string()),
                instrument_type: Some("BOND".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(updated.asset_id.as_deref(), Some("asset-bond"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_legacy_option_alias_keeps_custom_total() {
        let mut stored_asset = create_test_asset_with_instrument(
            "legacy-option",
            "AAPL260619C00150000",
            None,
            Some(InstrumentType::Equity),
            "USD",
        );
        stored_asset.instrument_key = Some("EQUITY:AAPL260619C00150000".to_string());
        let updated = save_grid_symbol_edit(
            stored_asset,
            dec!(12),
            AssetResolutionInput {
                id: Some("legacy-option".to_string()),
                symbol: Some("AAPL  260619C00150000".to_string()),
                instrument_type: Some("OPTION".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(updated.asset_id.as_deref(), Some("legacy-option"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_resending_stored_listing_keeps_custom_total() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-shop",
                "SHOP",
                Some("XNYS"),
                Some(InstrumentType::Equity),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-shop".to_string()),
                symbol: Some("SHOP".to_string()),
                exchange_mic: Some("XNYS".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(updated.asset_id.as_deref(), Some("asset-shop"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_exchange_change_to_unheld_listing_keeps_custom_total() {
        // Search returns `SHOP.TO` as `SHOP` on XTSE: the same instrument on
        // another listing. The row moves to that listing's asset and keeps
        // its custom total, as a currency-only correction does.
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-shop",
                "SHOP",
                Some("XNYS"),
                Some(InstrumentType::Equity),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-shop".to_string()),
                symbol: Some("SHOP".to_string()),
                exchange_mic: Some("XTSE".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("CAD".to_string()),
                quote_mode: Some("MARKET".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-shop"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_listing_with_display_code_only_keeps_custom_total() {
        let mut stored_asset = create_test_asset_with_instrument(
            "asset-shop",
            "SHOP",
            Some("XNYS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        stored_asset.instrument_symbol = None;
        let updated = save_grid_symbol_edit(
            stored_asset,
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-shop".to_string()),
                symbol: Some("SHOP".to_string()),
                exchange_mic: Some("XTSE".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("CAD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-shop"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn grid_edit_padded_option_symbol_keeps_custom_total() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-opt",
                "AAPL  260619C00150000",
                None,
                Some(InstrumentType::Option),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-opt".to_string()),
                symbol: Some("AAPL  260619C00150000".to_string()),
                instrument_type: Some("OPTION".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn listing_correction_with_trade_edit_uses_resolved_multiplier() {
        for resolution in ["picked", "picked-display", "found", "new"] {
            for edit in ["listing", "quantity", "price"] {
                let symbol = "AAPL260619C00150000";
                let stored_asset = create_test_asset_with_instrument(
                    "stored-option",
                    symbol,
                    Some("XNAS"),
                    Some(InstrumentType::Option),
                    "USD",
                );
                let mut assets = vec![stored_asset];
                if resolution != "new" {
                    let mut replacement = create_test_asset_with_instrument(
                        "replacement-option",
                        symbol,
                        Some("XNYS"),
                        Some(InstrumentType::Option),
                        "USD",
                    );
                    replacement.metadata = crate::assets::build_option_metadata(symbol, dec!(10));
                    if resolution == "picked-display" {
                        replacement.instrument_symbol = None;
                    }
                    assets.push(replacement);
                }
                let mut existing =
                    create_stored_activity("listing-edit", "acc-final", Some("stored-option"));
                existing.quantity = Some(dec!(1));
                existing.unit_price = Some(dec!(10));
                existing.fee = Some(dec!(0));
                existing.amount = Some(dec!(1200));
                let service = final_total_service("USD", assets, Some(existing));
                let mut update = create_test_activity_update(
                    "listing-edit",
                    "acc-final",
                    Some(AssetResolutionInput {
                        id: match resolution {
                            "picked" | "picked-display" => Some("replacement-option".to_string()),
                            "found" => Some("stored-option".to_string()),
                            _ => None,
                        },
                        symbol: Some(symbol.to_string()),
                        exchange_mic: Some("XNYS".to_string()),
                        instrument_type: Some("OPTION".to_string()),
                        quote_ccy: Some("USD".to_string()),
                        ..Default::default()
                    }),
                    "USD",
                );
                update.quantity = Some(Some(if edit == "quantity" { dec!(2) } else { dec!(1) }));
                update.unit_price = Some(Some(if edit == "price" { dec!(20) } else { dec!(10) }));
                update.amount = None;
                update.metadata = Some(r#"{"contract_multiplier": 10}"#.to_string());

                let updated = service.update_activity(update).await.expect("listing edit");
                assert_ne!(updated.asset_id.as_deref(), Some("stored-option"));
                assert_eq!(
                    updated.amount,
                    Some(if edit == "listing" {
                        dec!(1200)
                    } else {
                        dec!(200)
                    }),
                    "{resolution} / {edit}"
                );
                assert_eq!(
                    updated.needs_review,
                    edit != "listing",
                    "{resolution} / {edit}"
                );
            }
        }
    }

    #[tokio::test]
    async fn raw_fx_pair_correction_keeps_custom_total() {
        for symbol in ["EUR/GBP", "EURGBP=X"] {
            let updated = save_grid_symbol_edit(
                create_test_asset_with_instrument(
                    "asset-eur",
                    "EUR",
                    None,
                    Some(InstrumentType::Fx),
                    "USD",
                ),
                dec!(12),
                AssetResolutionInput {
                    id: Some("asset-eur".to_string()),
                    symbol: Some(symbol.to_string()),
                    instrument_type: Some("FX".to_string()),
                    ..Default::default()
                },
            )
            .await;

            assert_ne!(updated.asset_id.as_deref(), Some("asset-eur"));
            assert_eq!(updated.amount, Some(dec!(12)), "{symbol}");
            assert!(!updated.needs_review, "{symbol}");
        }
    }

    #[tokio::test]
    async fn grid_edit_crypto_quote_change_keeps_custom_total() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-btc",
                "BTC",
                None,
                Some(InstrumentType::Crypto),
                "USD",
            ),
            dec!(12),
            AssetResolutionInput {
                id: Some("asset-btc".to_string()),
                symbol: Some("BTC".to_string()),
                instrument_type: Some("CRYPTO".to_string()),
                quote_ccy: Some("EUR".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-btc"));
        assert_eq!(updated.amount, Some(dec!(12)));
        assert!(!updated.needs_review);
    }

    #[tokio::test]
    async fn currency_only_edit_resending_pair_identity_keeps_asset_and_custom_total() {
        for (instrument_type, symbol) in
            [(InstrumentType::Crypto, "BTC"), (InstrumentType::Fx, "EUR")]
        {
            let assets = ["USD", "EUR"]
                .into_iter()
                .map(|currency| {
                    create_test_asset_with_instrument(
                        &format!("pair-{currency}"),
                        symbol,
                        None,
                        Some(instrument_type.clone()),
                        currency,
                    )
                })
                .collect();
            let mut existing =
                create_stored_activity("currency-edit", "acc-final", Some("pair-USD"));
            existing.quantity = Some(dec!(1));
            existing.unit_price = Some(dec!(10));
            existing.fee = Some(dec!(0));
            existing.amount = Some(dec!(12));
            let service = final_total_service("USD", assets, Some(existing));
            let mut update = create_test_activity_update(
                "currency-edit",
                "acc-final",
                Some(AssetResolutionInput {
                    id: Some("pair-USD".to_string()),
                    symbol: Some(symbol.to_string()),
                    instrument_type: Some(instrument_type.as_db_str().to_string()),
                    ..Default::default()
                }),
                "EUR",
            );
            update.unit_price = Some(Some(dec!(10)));
            update.amount = None;

            let updated = service
                .update_activity(update)
                .await
                .expect("currency edit");

            assert_eq!(updated.asset_id.as_deref(), Some("pair-USD"));
            assert_eq!(updated.currency, "EUR");
            assert_eq!(updated.amount, Some(dec!(12)));
            assert!(!updated.needs_review);
        }
    }

    #[tokio::test]
    async fn unresolved_fx_replacement_with_blank_currencies_respects_pair_or_account_currency() {
        for (symbol, currency, amount) in [
            ("EUR/USD", "USD", dec!(10.12)),
            ("EURUSD=X", "USD", dec!(10.12)),
            ("EUR", "JPY", dec!(10)),
        ] {
            let asset = create_test_asset_with_instrument(
                "aapl",
                "AAPL",
                Some("XNAS"),
                Some(InstrumentType::Equity),
                "USD",
            );
            let mut existing = create_stored_activity("fx-edit", "acc-final", Some("aapl"));
            existing.quantity = Some(dec!(1));
            existing.unit_price = Some(dec!(10.1234));
            existing.fee = Some(dec!(0));
            existing.amount = Some(dec!(12));
            let service = final_total_service("JPY", vec![asset], Some(existing));
            let mut update = create_test_activity_update(
                "fx-edit",
                "acc-final",
                Some(AssetResolutionInput {
                    symbol: Some(symbol.to_string()),
                    instrument_type: Some("FX".to_string()),
                    ..Default::default()
                }),
                "",
            );
            update.unit_price = Some(Some(dec!(10.1234)));
            update.amount = None;

            let updated = service
                .update_activity(update)
                .await
                .expect("FX replacement");

            assert_ne!(updated.asset_id.as_deref(), Some("aapl"), "{symbol}");
            assert_eq!(updated.currency, currency, "{symbol}");
            assert_eq!(updated.amount, Some(amount), "{symbol}");
            assert!(updated.needs_review, "{symbol}");
        }
    }

    #[tokio::test]
    async fn conflicting_crypto_quote_field_uses_pair_quote_on_create_update_and_import() {
        for surface in ["create", "update", "import"] {
            let account = create_test_account("acc-final", "USD");
            let account_service = Arc::new(MockAccountService::new());
            account_service.add_account(account.clone());
            let asset_service = Arc::new(MockAssetService::new());
            asset_service.add_asset(create_test_asset_with_instrument(
                "btc-usd",
                "BTC",
                None,
                Some(InstrumentType::Crypto),
                "USD",
            ));
            let repository = Arc::new(MockActivityRepository::new());
            let mut existing = create_stored_activity("stored-btc", "acc-final", Some("btc-usd"));
            existing.quantity = Some(dec!(1));
            existing.unit_price = Some(dec!(10));
            existing.fee = Some(dec!(0));
            existing.amount = Some(dec!(12));
            repository.add_activity(existing);
            let service = ActivityService::new(
                repository,
                account_service,
                asset_service.clone(),
                Arc::new(MockFxService::new()),
                Arc::new(MockQuoteService),
            );
            let mut activity = statement_buy("pair-quote", None, dec!(0));
            activity.asset = Some(AssetResolutionInput {
                id: Some("btc-usd".to_string()),
                symbol: Some("BTC-EUR".to_string()),
                instrument_type: Some("CRYPTO".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            });
            activity.quantity = Some(dec!(1));
            activity.unit_price = Some(dec!(10));
            activity.currency = "EUR".to_string();

            let asset_id = match surface {
                "create" => {
                    service
                        .create_activity(activity)
                        .await
                        .expect("create pair")
                        .asset_id
                }
                "update" => {
                    let mut update = create_test_activity_update(
                        "stored-btc",
                        "acc-final",
                        activity.asset,
                        "EUR",
                    );
                    update.unit_price = Some(Some(dec!(10)));
                    update.amount = None;
                    let updated = service.update_activity(update).await.expect("update pair");
                    assert_eq!(updated.amount, Some(dec!(12)));
                    assert!(!updated.needs_review);
                    updated.asset_id
                }
                _ => {
                    let result = service
                        .prepare_activities_for_import(vec![activity], &account)
                        .await
                        .expect("prepare pair import");
                    assert!(result.errors.is_empty(), "{:?}", result.errors);
                    let batches = asset_service.ensure_asset_input_batches.lock().unwrap();
                    let spec = &batches[0][0];
                    assert_eq!(spec.quote_ccy, "EUR");
                    assert_eq!(spec.requested_quote_ccy.as_deref(), Some("EUR"));
                    result.prepared[0].resolved_asset_id.clone()
                }
            };
            assert_ne!(asset_id.as_deref(), Some("btc-usd"), "{surface}");
            let asset = asset_service
                .get_asset_by_id(asset_id.as_deref().expect("resolved asset"))
                .expect("pair asset");
            assert_eq!(asset.quote_ccy, "EUR", "{surface}");
        }
    }

    #[tokio::test]
    async fn grid_paste_of_other_crypto_pair_over_stored_id_moves_to_that_pair() {
        // Pasting `BTC-EUR` over a saved BTC/USD row: the pair names its quote
        // currency even when no quote currency field is sent. The row moves to
        // BTC/EUR and, as a listing correction, keeps its custom total.
        for instrument_type in [None, Some("CRYPTO".to_string())] {
            let updated = save_grid_symbol_edit(
                create_test_asset_with_instrument(
                    "asset-btc",
                    "BTC",
                    None,
                    Some(InstrumentType::Crypto),
                    "USD",
                ),
                dec!(12),
                AssetResolutionInput {
                    id: Some("asset-btc".to_string()),
                    symbol: Some("BTC-EUR".to_string()),
                    instrument_type: instrument_type.clone(),
                    ..Default::default()
                },
            )
            .await;

            assert_ne!(
                updated.asset_id.as_deref(),
                Some("asset-btc"),
                "{instrument_type:?}"
            );
            assert_eq!(updated.amount, Some(dec!(12)), "{instrument_type:?}");
            assert!(!updated.needs_review, "{instrument_type:?}");
        }
    }

    #[tokio::test]
    async fn type_only_change_to_option_uses_option_multiplier() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-aapl",
                "AAPL",
                Some("XNAS"),
                Some(InstrumentType::Equity),
                "USD",
            ),
            dec!(10),
            AssetResolutionInput {
                id: Some("asset-aapl".to_string()),
                symbol: Some("AAPL".to_string()),
                instrument_type: Some("OPTION".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-aapl"));
        assert_eq!(updated.amount, Some(dec!(1000)));
    }

    #[tokio::test]
    async fn type_only_change_from_option_drops_option_multiplier() {
        let updated = save_grid_symbol_edit(
            create_test_asset_with_instrument(
                "asset-opt",
                "AAPL260619C00150000",
                None,
                Some(InstrumentType::Option),
                "USD",
            ),
            dec!(1000),
            AssetResolutionInput {
                id: Some("asset-opt".to_string()),
                symbol: Some("AAPL260619C00150000".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("USD".to_string()),
                ..Default::default()
            },
        )
        .await;

        assert_ne!(updated.asset_id.as_deref(), Some("asset-opt"));
        assert_eq!(updated.amount, Some(dec!(10)));
    }

    #[tokio::test]
    async fn grid_edit_option_replacement_uses_existing_multiplier_before_creation_seed() {
        for (include_id, replacement_multiplier, expected_amount) in [
            (true, None, dec!(100)),
            (true, Some(dec!(20)), dec!(200)),
            (false, None, dec!(100)),
            (false, Some(dec!(100)), dec!(1000)),
        ] {
            let mut stored_asset = create_test_asset_with_instrument(
                "stored-option",
                "AAPL260619C00150000",
                None,
                Some(InstrumentType::Option),
                "USD",
            );
            stored_asset.metadata =
                crate::assets::build_option_metadata("AAPL260619C00150000", dec!(50));
            let mut assets = vec![stored_asset];
            if let Some(multiplier) = replacement_multiplier {
                let mut replacement = create_test_asset_with_instrument(
                    "replacement-option",
                    "AAPL260619C00160000",
                    None,
                    Some(InstrumentType::Option),
                    "USD",
                );
                replacement.metadata =
                    crate::assets::build_option_metadata("AAPL260619C00160000", multiplier);
                assets.push(replacement);
            }
            let mut existing =
                create_stored_activity("mini-option-row", "acc-final", Some("stored-option"));
            existing.quantity = Some(dec!(1));
            existing.unit_price = Some(dec!(10));
            existing.fee = Some(dec!(0));
            existing.amount = Some(dec!(500));
            let service = final_total_service("USD", assets, Some(existing));
            let mut update = create_test_activity_update(
                "mini-option-row",
                "acc-final",
                Some(AssetResolutionInput {
                    id: include_id.then(|| "stored-option".to_string()),
                    symbol: Some("AAPL260619C00160000".to_string()),
                    instrument_type: Some("OPTION".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                "USD",
            );
            update.unit_price = Some(Some(dec!(10)));
            update.amount = None;
            update.metadata = Some(r#"{"contract_multiplier": 10}"#.to_string());

            let updated = service.update_activity(update).await.expect("option edit");
            assert_ne!(updated.asset_id.as_deref(), Some("stored-option"));
            assert_eq!(updated.amount, Some(expected_amount));
            if replacement_multiplier.is_some() {
                assert_eq!(updated.asset_id.as_deref(), Some("replacement-option"));
            }
            assert!(!updated.needs_review);
        }
    }

    #[tokio::test]
    async fn test_create_split_rejects_missing_amount_ratio() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("split-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "SPLIT".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("positive amount ratio"));
    }

    #[tokio::test]
    async fn test_create_split_accepts_negative_amount_after_normalization() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        )
        .with_event_sink(event_sink.clone());

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("split-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "SPLIT".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(-2)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;

        assert!(result.is_ok());
        assert_eq!(result.unwrap().amount, Some(dec!(2)));
        assert!(event_sink.events().iter().any(|event| matches!(
            event,
            DomainEvent::AssetSplitActivitiesChanged { asset_ids, .. }
                if asset_ids == &["AAPL".to_string()]
        )));
    }

    #[tokio::test]
    async fn test_update_to_split_rejects_missing_amount_ratio() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        activity_repository.add_activity(create_stored_activity(
            "activity-1",
            "acc-1",
            Some("AAPL"),
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let mut update = create_test_activity_update(
            "activity-1",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "SPLIT".to_string();
        update.quantity = None;
        update.unit_price = None;
        update.amount = None;

        let result = activity_service.update_activity(update).await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("positive amount ratio"));
    }

    #[tokio::test]
    async fn test_update_existing_split_allows_omitted_amount_ratio() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let mut existing = create_stored_activity("activity-1", "acc-1", Some("AAPL"));
        existing.activity_type = "SPLIT".to_string();
        existing.amount = Some(dec!(2));
        existing.quantity = None;
        existing.unit_price = None;
        activity_repository.add_activity(existing);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let mut update = create_test_activity_update(
            "activity-1",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "SPLIT".to_string();
        update.quantity = None;
        update.unit_price = None;
        update.amount = None;
        update.notes = Some(Some("Updated note".to_string()));

        let result = activity_service.update_activity(update).await;

        assert!(result.is_ok());
        let updated = result.unwrap();
        assert_eq!(updated.amount, Some(dec!(2)));
        assert_eq!(updated.notes.as_deref(), Some("Updated note"));
    }

    #[tokio::test]
    async fn credit_card_accounts_reject_investment_activity_types() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut account = create_test_account("card-1", "USD");
        account.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(account);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "card-1".to_string(),
            asset: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let err = activity_service
            .create_activity(new_activity)
            .await
            .expect_err("credit cards should reject investment activity types");

        assert!(err
            .to_string()
            .contains("BUY activities are not supported for credit card accounts"));
    }

    /// A credit card can send money out as a transfer: a balance transfer to
    /// another card, a cash advance into a bank account, or funding a wallet
    /// such as PayPal (#1227). The card's cash math already books TRANSFER_OUT
    /// as more owed, and an unlinked one is neither spending nor income.
    #[tokio::test]
    async fn credit_card_accounts_accept_transfer_out() {
        let account_service = Arc::new(MockAccountService::new());
        let mut account = create_test_account("card-1", "USD");
        account.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(account);

        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        activity_service
            .create_activity(create_test_cash_create(
                "balance-transfer",
                "card-1",
                "TRANSFER_OUT",
                "USD",
            ))
            .await
            .expect("credit cards should accept TRANSFER_OUT");

        let err = activity_service
            .create_activity(create_test_cash_create("gift", "card-1", "DEPOSIT", "USD"))
            .await
            .expect_err("credit cards should still reject DEPOSIT");
        assert!(err
            .to_string()
            .contains("DEPOSIT activities are not supported for credit card accounts"));
    }

    /// A card holds no deposits, so a payment saved as a refund/credit is
    /// reclassified straight to TRANSFER_IN and back, with the same transfer
    /// metadata handling as a deposit (#2740).
    #[tokio::test]
    async fn credit_card_refund_and_payment_reclassify_both_ways() {
        let account_service = Arc::new(MockAccountService::new());
        let mut account = create_test_account("card-1", "USD");
        account.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(account);
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        activity_service
            .create_activity(NewActivity {
                subtype: Some("REFUND".to_string()),
                ..create_test_cash_create("card-payment", "card-1", "CREDIT", "USD")
            })
            .await
            .expect("credit cards accept CREDIT");

        let mut update = create_test_activity_update("card-payment", "card-1", None, "USD");
        update.activity_type = "TRANSFER_IN".to_string();
        update.quantity = None;
        update.unit_price = None;
        update.fee = None;
        update.amount = None;
        let payment = activity_service
            .update_activity(update.clone())
            .await
            .expect("a card refund becomes a payment");
        assert_eq!(payment.activity_type, "TRANSFER_IN");
        assert_eq!(payment.subtype, None);
        assert_eq!(payment.amount, Some(dec!(100)));
        assert_eq!(
            payment
                .metadata
                .as_ref()
                .and_then(|m| m.pointer("/flow/is_external")),
            Some(&json!(true))
        );

        update.activity_type = "CREDIT".to_string();
        let refund = activity_service
            .update_activity(update)
            .await
            .expect("a card payment becomes a refund again");
        assert_eq!(refund.activity_type, "CREDIT");
        assert_eq!(refund.amount, Some(dec!(100)));
        assert!(refund
            .metadata
            .as_ref()
            .and_then(|m| m.pointer("/flow/is_external"))
            .is_none());
    }

    /// A card's payment moved to a bank as a refund is the bank's refund: it
    /// keeps the subtype the edit sends, and loses its transfer flags.
    #[tokio::test]
    async fn card_payment_moved_to_a_bank_as_a_refund_keeps_its_subtype() {
        let account_service = Arc::new(MockAccountService::new());
        let mut card = create_test_account("card-1", "USD");
        card.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(card);
        account_service.add_account(create_test_account("bank-1", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        activity_service
            .create_activity(NewActivity {
                metadata: Some(json!({"flow": {"is_external": true}}).to_string()),
                ..create_test_cash_create("card-payment", "card-1", "TRANSFER_IN", "USD")
            })
            .await
            .expect("cards accept a payment");

        let mut update = create_test_activity_update("card-payment", "bank-1", None, "USD");
        update.activity_type = "CREDIT".to_string();
        update.subtype = Some("REIMBURSEMENT".to_string());
        update.quantity = None;
        update.unit_price = None;
        update.fee = None;
        update.amount = None;
        let refund = activity_service
            .update_activity(update)
            .await
            .expect("the payment becomes the bank's refund");
        assert_eq!(refund.account_id, "bank-1");
        assert_eq!(refund.activity_type, "CREDIT");
        assert_eq!(refund.subtype.as_deref(), Some("REIMBURSEMENT"));
        assert!(refund
            .metadata
            .as_ref()
            .and_then(|m| m.pointer("/flow/is_external"))
            .is_none());
    }

    /// On a bank a credit is income or a refund: turning a one-sided transfer
    /// into one keeps the subtype the edit sends, unlike a card's payment.
    #[tokio::test]
    async fn bank_transfer_in_becoming_a_credit_keeps_its_subtype() {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("bank-1", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        activity_service
            .create_activity(create_test_cash_create(
                "bank-in",
                "bank-1",
                "TRANSFER_IN",
                "USD",
            ))
            .await
            .expect("banks accept TRANSFER_IN");

        let mut update = create_test_activity_update("bank-in", "bank-1", None, "USD");
        update.activity_type = "CREDIT".to_string();
        update.subtype = Some("REIMBURSEMENT".to_string());
        update.quantity = None;
        update.unit_price = None;
        update.fee = None;
        update.amount = None;
        let credit = activity_service
            .update_activity(update)
            .await
            .expect("a bank transfer becomes a credit");
        assert_eq!(credit.activity_type, "CREDIT");
        assert_eq!(credit.subtype.as_deref(), Some("REIMBURSEMENT"));
    }

    /// A security transfer on a card account: TRANSFER_IN/OUT with an asset.
    fn create_test_card_security_transfer(id: &str, activity_type: &str) -> NewActivity {
        NewActivity {
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            quantity: Some(dec!(10)),
            ..create_test_cash_create(id, "card-1", activity_type, "USD")
        }
    }

    const CARD_SECURITY_TRANSFER_ERROR: &str =
        "Securities transfers are not supported for credit card accounts";

    /// A card holds no positions: transfers on it move cash only, whichever
    /// direction, on every write path.
    #[tokio::test]
    async fn credit_card_accounts_reject_security_transfers() {
        let asset_service = Arc::new(MockAssetService::new());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.add_activity(create_stored_activity(
            "activity-1",
            "card-1",
            Some("AAPL"),
        ));
        let activity_service = ActivityService::new(
            activity_repository,
            mixed_account_service(),
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        for activity_type in ["TRANSFER_OUT", "TRANSFER_IN"] {
            let err = activity_service
                .create_activity(create_test_card_security_transfer(
                    "card-security",
                    activity_type,
                ))
                .await
                .expect_err("credit cards should reject security transfers");
            assert!(
                err.to_string().contains(CARD_SECURITY_TRANSFER_ERROR),
                "{activity_type}: {err}"
            );
        }

        let mut update = create_test_activity_update(
            "activity-1",
            "card-1",
            Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "TRANSFER_OUT".to_string();
        let err = activity_service
            .update_activity(update)
            .await
            .expect_err("credit cards should reject security transfer updates");
        assert!(err.to_string().contains(CARD_SECURITY_TRANSFER_ERROR));

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![create_test_card_security_transfer(
                    "card-security",
                    "TRANSFER_OUT",
                )],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("bulk mutation reports row errors");
        assert!(result.created.is_empty());
        assert!(
            result
                .errors
                .iter()
                .any(|error| error.message.contains(CARD_SECURITY_TRANSFER_ERROR)),
            "expected the security transfer to be refused, got {:?}",
            result.errors
        );
    }

    fn create_test_card_import(
        activity_type: &str,
        symbol: &str,
        quantity: Option<Decimal>,
    ) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: symbol.to_string(),
            activity_type: activity_type.to_string(),
            quantity,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: if quantity.is_some() {
                None
            } else {
                Some(dec!(100))
            },
            comment: None,
            account_id: Some("card-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    fn card_import_check_service() -> ActivityService {
        let asset_service = Arc::new(MockAssetService::new());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            mixed_account_service(),
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    #[tokio::test]
    async fn credit_card_import_check_flags_security_transfers() {
        let result = card_import_check_service()
            .check_activities_import(vec![create_test_card_import(
                "TRANSFER_OUT",
                "AAPL",
                Some(dec!(10)),
            )])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        assert!(!result[0].is_valid);
        assert!(result[0]
            .errors
            .as_ref()
            .and_then(|errors| errors.get("symbol"))
            .is_some_and(|messages| messages
                .iter()
                .any(|message| message == CARD_SECURITY_TRANSFER_ERROR)));
    }

    /// A cash placeholder in the symbol column is cleared on import, so it must
    /// not read as a security on a card.
    #[tokio::test]
    async fn credit_card_import_check_accepts_cash_transfers_with_placeholder_symbols() {
        let service = card_import_check_service();
        for activity_type in ["TRANSFER_IN", "TRANSFER_OUT"] {
            for symbol in ["", "-", "--", "$CASH", "$USD", "$CASH-USD", "CASH:USD"] {
                let result = service
                    .check_activities_import(vec![create_test_card_import(
                        activity_type,
                        symbol,
                        None,
                    )])
                    .await
                    .expect("import check should succeed");

                assert!(
                    result[0].is_valid,
                    "{activity_type} with symbol {symbol:?}: {:?}",
                    result[0].errors
                );
            }
        }
    }

    #[tokio::test]
    async fn sync_prepare_marks_credit_card_security_transfer_as_review_draft() {
        let account_service = mixed_account_service();
        let account = account_service
            .get_account("card-1")
            .expect("card account exists");
        let asset_service = Arc::new(MockAssetService::new());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    status: Some(ActivityStatus::Posted),
                    needs_review: Some(false),
                    source_system: Some("SNAPTRADE".to_string()),
                    ..create_test_card_security_transfer("card-security", "TRANSFER_OUT")
                }],
                &account,
            )
            .await
            .expect("sync preparation should keep the row for review");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.needs_review, Some(true));
        assert_eq!(prepared.status, Some(ActivityStatus::Draft));
    }

    /// The reserved cash symbol names the account's cash, not a security
    /// (#1335). Sent through the bulk endpoint as `{ symbol: "$CASH-USD" }`, it
    /// used to be parsed as a ticker: every row got a minted "$CASH" asset,
    /// which a quote provider then tried to price, and a TRANSFER leg carrying
    /// it booked no cash and could not be paired.
    #[tokio::test]
    async fn bulk_create_treats_the_cash_symbol_as_cash_for_every_cash_type() {
        let account_service = Arc::new(MockAccountService::new());
        let mut bank = create_test_account("bank-1", "USD");
        bank.account_type = "CASH".to_string();
        account_service.add_account(bank);
        let asset_service = Arc::new(MockAssetService::new());
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let types = [
            "DEPOSIT",
            "WITHDRAWAL",
            "TRANSFER_IN",
            "TRANSFER_OUT",
            "CREDIT",
            "FEE",
            "INTEREST",
        ];
        let creates = types
            .iter()
            .map(|t| {
                let mut create = create_test_cash_create(&format!("row-{t}"), "bank-1", t, "USD");
                create.asset = Some(AssetResolutionInput {
                    symbol: Some("$CASH-USD".to_string()),
                    ..Default::default()
                });
                create
            })
            .collect();
        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates,
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("bulk create should succeed");

        assert!(
            result.errors.is_empty(),
            "unexpected errors: {:?}",
            result.errors
        );
        assert_eq!(result.created.len(), types.len());
        for activity in &result.created {
            assert_eq!(
                activity.asset_id, None,
                "{} should book cash, not a security",
                activity.activity_type
            );
        }
        assert!(
            asset_service.get_assets().unwrap().is_empty(),
            "no asset should be minted for the cash symbol"
        );
    }

    /// The reported case (#1335): a transfer pair sent with the cash symbol
    /// and a shared group keeps the group, because both legs are cash.
    #[tokio::test]
    async fn bulk_create_keeps_the_group_on_a_cash_symbol_transfer_pair() {
        let account_service = Arc::new(MockAccountService::new());
        for id in ["bank-a", "bank-b"] {
            let mut account = create_test_account(id, "USD");
            account.account_type = "CASH".to_string();
            account_service.add_account(account);
        }
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let leg = |id: &str, account: &str, activity_type: &str| {
            let mut create = create_test_cash_create(id, account, activity_type, "USD");
            create.asset = Some(AssetResolutionInput {
                symbol: Some("$CASH-USD".to_string()),
                ..Default::default()
            });
            create.source_group_id = Some("grp-1".to_string());
            create
        };

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    leg("out", "bank-a", "TRANSFER_OUT"),
                    leg("in", "bank-b", "TRANSFER_IN"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("bulk create should succeed");

        assert!(
            result.errors.is_empty(),
            "unexpected errors: {:?}",
            result.errors
        );
        for activity in &result.created {
            assert_eq!(activity.asset_id, None);
            assert_eq!(activity.source_group_id.as_deref(), Some("grp-1"));
        }
    }

    /// Cash-only create for the mixed-account bulk tests below. `currency` is
    /// passed through verbatim so a test can leave it empty and observe which
    /// account currency preparation falls back to.
    fn create_test_cash_create(
        id: &str,
        account_id: &str,
        activity_type: &str,
        currency: &str,
    ) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: Some(id.to_string()),
            account_id: account_id.to_string(),
            asset: None,
            activity_type: activity_type.to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: currency.to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: Some(id.to_string()),
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }
    }

    fn mixed_account_service() -> Arc<MockAccountService> {
        let account_service = Arc::new(MockAccountService::new());

        let mut card = create_test_account("card-1", "USD");
        card.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(card);

        let mut bank = create_test_account("bank-1", "USD");
        bank.account_type = "CASH".to_string();
        account_service.add_account(bank);

        account_service
    }

    /// A credit-card row must not disqualify a later row that belongs to a
    /// different account. Regression test: preparation used to validate the
    /// whole batch against the first create's account, so this ordering failed
    /// with "DEPOSIT activities are not supported for credit card accounts".
    #[tokio::test]
    async fn bulk_create_validates_each_row_against_its_own_account() {
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            mixed_account_service(),
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    create_test_cash_create("card-purchase", "card-1", "WITHDRAWAL", "USD"),
                    create_test_cash_create("bank-deposit", "bank-1", "DEPOSIT", "USD"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("mixed-account bulk create should succeed");

        assert!(
            result.errors.is_empty(),
            "expected no errors, got {:?}",
            result.errors
        );
        assert_eq!(result.created.len(), 2);
        assert_eq!(
            result
                .created
                .iter()
                .map(|activity| activity.account_id.as_str())
                .collect::<Vec<_>>(),
            vec!["card-1", "bank-1"],
            "created rows should stay in request order"
        );
    }

    /// The same two rows in the opposite order must behave identically.
    #[tokio::test]
    async fn bulk_create_mixed_accounts_is_order_independent() {
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            mixed_account_service(),
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    create_test_cash_create("bank-deposit", "bank-1", "DEPOSIT", "USD"),
                    create_test_cash_create("card-purchase", "card-1", "WITHDRAWAL", "USD"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("mixed-account bulk create should succeed in either order");

        assert!(
            result.errors.is_empty(),
            "expected no errors, got {:?}",
            result.errors
        );
        assert_eq!(result.created.len(), 2);
        assert_eq!(
            result
                .created
                .iter()
                .map(|activity| activity.account_id.as_str())
                .collect::<Vec<_>>(),
            vec!["bank-1", "card-1"],
            "created rows should stay in request order"
        );
    }

    /// Per-account validation must still reject a row that its own account
    /// disallows, and report it against that row rather than the batch.
    #[tokio::test]
    async fn bulk_create_still_rejects_row_invalid_for_its_own_account() {
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            mixed_account_service(),
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    create_test_cash_create("bank-deposit", "bank-1", "DEPOSIT", "USD"),
                    create_test_cash_create("card-deposit", "card-1", "DEPOSIT", "USD"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("bulk mutation should return structured errors");

        assert!(result.created.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].id.as_deref(), Some("card-deposit"));
        assert!(
            result.errors[0]
                .message
                .contains("DEPOSIT activities are not supported for credit card accounts"),
            "unexpected message: {}",
            result.errors[0].message
        );
    }

    /// Preparation also resolves a missing activity currency from the account,
    /// so a mixed-currency batch must fall back per row, not per batch.
    #[tokio::test]
    async fn bulk_create_resolves_missing_currency_from_each_row_account() {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        account_service.add_account(create_test_account("acc-eur", "EUR"));

        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    create_test_cash_create("usd-deposit", "acc-usd", "DEPOSIT", ""),
                    create_test_cash_create("eur-deposit", "acc-eur", "DEPOSIT", ""),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("mixed-currency bulk create should succeed");

        assert!(
            result.errors.is_empty(),
            "expected no errors, got {:?}",
            result.errors
        );
        assert_eq!(
            result
                .created
                .iter()
                .map(|activity| (activity.account_id.as_str(), activity.currency.as_str()))
                .collect::<Vec<_>>(),
            vec![("acc-usd", "USD"), ("acc-eur", "EUR")],
            "each row should inherit its own account currency"
        );
    }

    #[tokio::test]
    async fn credit_card_accounts_reject_investment_activity_updates() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut account = create_test_account("card-1", "USD");
        account.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(account);
        asset_service.add_asset(create_test_asset("AAPL", "USD"));
        activity_repository.add_activity(create_stored_activity(
            "activity-1",
            "card-1",
            Some("AAPL"),
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let update = create_test_activity_update(
            "activity-1",
            "card-1",
            Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            "USD",
        );

        let err = activity_service
            .update_activity(update)
            .await
            .expect_err("credit cards should reject investment activity updates");

        assert!(err
            .to_string()
            .contains("BUY activities are not supported for credit card accounts"));
    }

    #[tokio::test]
    async fn sync_prepare_marks_unsupported_credit_card_activity_as_review_draft() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut account = create_test_account("card-1", "USD");
        account.account_type = "CREDIT_CARD".to_string();
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("card-buy".to_string()),
                    account_id: "card-1".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("AAPL".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(1)),
                    unit_price: Some(dec!(100)),
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(100)),
                    status: Some(ActivityStatus::Posted),
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: Some(false),
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("card-buy".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should preserve unsupported card rows for review");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.needs_review, Some(true));
        assert_eq!(prepared.status, Some(ActivityStatus::Draft));
    }

    /// Test: When creating an activity where the activity currency matches the account currency,
    /// but the asset has a different currency, we should still register the FX pair for the asset currency.
    ///
    /// Scenario:
    /// - Account currency: USD
    /// - Asset currency: EUR (e.g., European stock)
    /// - Activity currency: USD (frontend sends account currency for new assets not in lookup)
    ///
    /// Expected: FX pair USD/EUR should be registered
    #[tokio::test]
    async fn test_registers_fx_pair_for_asset_currency_different_from_account() {
        // Setup
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        // Create account with USD currency
        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Create asset with EUR currency (different from account)
        let asset = create_test_asset("NESN", "EUR");
        asset_service.add_asset(asset);

        // Create the activity service
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service.clone(),
            quote_service,
        );

        // Create activity with USD currency (same as account) but for EUR asset
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("NESN".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(), // Same as account currency
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        // Execute
        let result = activity_service.create_activity(new_activity).await;

        // Assert
        assert!(result.is_ok());

        // Check that FX pair was registered for asset currency
        let registered_pairs = fx_service.get_registered_pairs();

        // Should have registered EUR/USD (from=EUR asset currency, to=USD account currency)
        // This creates FX:EUR:USD for converting EUR values to account's USD
        assert!(
            registered_pairs.contains(&("EUR".to_string(), "USD".to_string())),
            "Expected FX pair EUR/USD to be registered for asset currency. Registered pairs: {:?}",
            registered_pairs
        );
    }

    /// Test: When activity currency differs from account currency, register that FX pair
    #[tokio::test]
    async fn test_registers_fx_pair_for_activity_currency_different_from_account() {
        // Setup
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        // Create account with USD currency
        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Create asset with EUR currency
        let asset = create_test_asset("NESN", "EUR");
        asset_service.add_asset(asset);

        // Create the activity service
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service.clone(),
            quote_service,
        );

        // Create activity with EUR currency (different from account USD)
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("NESN".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(100)),
            currency: "EUR".to_string(), // Different from account currency
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        // Execute
        let result = activity_service.create_activity(new_activity).await;

        // Assert
        assert!(result.is_ok());

        // Check that FX pair was registered
        let registered_pairs = fx_service.get_registered_pairs();

        // Should have registered EUR/USD (from=EUR activity currency, to=USD account currency)
        // This creates FX:EUR:USD for converting EUR values to account's USD
        assert!(
            registered_pairs.contains(&("EUR".to_string(), "USD".to_string())),
            "Expected FX pair EUR/USD to be registered. Registered pairs: {:?}",
            registered_pairs
        );
    }

    #[tokio::test]
    async fn test_duplicate_manual_create_returns_clear_error() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let duplicate_activity = NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-02-27T21:32:00Z".to_string(),
            quantity: Some(dec!(25)),
            unit_price: Some(dec!(51.90)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        activity_service
            .create_activity(duplicate_activity.clone())
            .await
            .expect("first create should succeed");
        let err = activity_service
            .create_activity(duplicate_activity)
            .await
            .expect_err("second identical create should be rejected as duplicate");

        assert!(
            err.to_string().contains("Duplicate activity detected"),
            "error should clearly explain duplicate detection: {}",
            err
        );
        // Clients get a specific refusal, not the generic internal error.
        assert_eq!(err.public_error().error_code, "DUPLICATE_ACTIVITY");
    }

    #[tokio::test]
    async fn test_create_allows_same_trade_with_different_tax() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let taxable_activity = NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-02-27T21:32:00Z".to_string(),
            quantity: Some(dec!(25)),
            unit_price: Some(dec!(51.90)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: Some(dec!(1)),
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        activity_service
            .create_activity(taxable_activity.clone())
            .await
            .expect("first create should succeed");

        // `tax` is not part of the idempotency hash, but the final cash amount
        // is, and the writer derives it from quantity, price, fee and tax. Two
        // trades that differ only in tax therefore carry different authoritative
        // totals and are distinct activities.
        let mut different_tax_activity = taxable_activity;
        different_tax_activity.tax = Some(dec!(2));
        let second = activity_service
            .create_activity(different_tax_activity)
            .await
            .expect("a different authoritative total is a distinct activity");

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2);
        let first = stored
            .iter()
            .find(|activity| activity.id != second.id)
            .expect("first activity remains stored");
        assert_eq!(first.amount, Some(dec!(1298.50)));
        assert_eq!(second.amount, Some(dec!(1299.50)));
        assert_ne!(
            first.idempotency_key, second.idempotency_key,
            "the derived final amount must separate the two keys"
        );
    }

    #[tokio::test]
    async fn test_create_rejects_identical_trade_as_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let trade = NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-02-27T21:32:00Z".to_string(),
            quantity: Some(dec!(25)),
            unit_price: Some(dec!(51.90)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: Some(dec!(1)),
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        activity_service
            .create_activity(trade.clone())
            .await
            .expect("first create should succeed");

        let err = activity_service
            .create_activity(trade)
            .await
            .expect_err("an identical trade is still a duplicate");

        assert!(
            err.to_string().contains("Duplicate activity detected"),
            "error should clearly explain duplicate detection: {}",
            err
        );
        assert_eq!(
            activity_repository
                .get_activities()
                .expect("stored activities should be readable")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn test_source_record_id_changes_idempotency_for_provider_create() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let provider_activity_one = NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-02-27T21:32:00Z".to_string(),
            quantity: Some(dec!(25)),
            unit_price: Some(dec!(51.90)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("provider-1".to_string()),
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let mut provider_activity_two = provider_activity_one.clone();
        provider_activity_two.source_record_id = Some("provider-2".to_string());

        activity_service
            .create_activity(provider_activity_one)
            .await
            .expect("first provider create should succeed");
        activity_service
            .create_activity(provider_activity_two)
            .await
            .expect("second provider create with different source record id should succeed");
    }

    #[tokio::test]
    async fn test_bulk_create_assigns_idempotency_key() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset("AAPL", "USD"));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let request = ActivityBulkMutationRequest {
            creates: vec![NewActivity {
                payee: None,
                description: None,
                id: Some("temp-1".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("AAPL".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2026-02-27T21:32:00Z".to_string(),
                quantity: Some(dec!(25)),
                unit_price: Some(dec!(51.90)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: None,
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            }],
            updates: vec![],
            delete_ids: vec![],
        };

        let result = activity_service
            .bulk_mutate_activities(request)
            .await
            .expect("bulk create should succeed");

        assert_eq!(result.created.len(), 1);
        let key = result.created[0]
            .idempotency_key
            .as_deref()
            .expect("bulk create should assign idempotency key");
        assert_eq!(key.len(), 64, "key should be a sha256 hex string");
    }

    #[tokio::test]
    async fn test_bulk_update_preserves_existing_asset_and_subtype_when_omitted() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "ETH",
            "ETH",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));

        let mut existing = create_stored_activity("staking-1", "acc-1", Some("ETH"));
        existing.activity_type = "INTEREST".to_string();
        existing.subtype = Some("STAKING_REWARD".to_string());
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(100));
        existing.amount = Some(dec!(100));
        activity_repository.add_activity(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let mut update = create_test_activity_update("staking-1", "acc-1", None, "USD");
        update.activity_type = "INTEREST".to_string();
        update.subtype = None;
        update.quantity = None;
        update.unit_price = None;
        update.amount = None;

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .expect("bulk update should succeed");

        assert!(result.errors.is_empty());
        assert_eq!(result.updated.len(), 1);
        assert_eq!(result.updated[0].asset_id.as_deref(), Some("ETH"));
        assert_eq!(result.updated[0].subtype.as_deref(), Some("STAKING_REWARD"));
        assert_eq!(result.updated[0].quantity, Some(dec!(1)));
        assert_eq!(result.updated[0].unit_price, Some(dec!(100)));
    }

    #[tokio::test]
    async fn test_update_requires_explicit_clear_and_rejects_clear_for_required_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-1", "USD"));

        let mut existing = create_stored_activity("adjustment-1", "acc-1", Some("AAPL"));
        existing.activity_type = "ADJUSTMENT".to_string();
        existing.subtype = Some("CASH_SWEEP".to_string());
        activity_repository.add_activity(existing);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let mut clear = create_test_activity_update(
            "adjustment-1",
            "acc-1",
            Some(AssetResolutionInput::default()),
            "USD",
        );
        clear.activity_type = "ADJUSTMENT".to_string();
        clear.subtype = Some("CASH_SWEEP".to_string());
        clear.quantity = Some(None);
        clear.unit_price = Some(None);
        clear.amount = Some(Some(dec!(25)));

        let cleared = activity_service
            .update_activity(clear)
            .await
            .expect("optional adjustment asset should clear explicitly");
        assert_eq!(cleared.asset_id, None);

        let required_clear = create_test_activity_update(
            "adjustment-1",
            "acc-1",
            Some(AssetResolutionInput::default()),
            "USD",
        );
        let error = activity_service
            .update_activity(required_clear)
            .await
            .expect_err("BUY must reject an explicit asset clear");
        assert!(error.to_string().contains("asset_id or symbol"));
    }

    /// An update that names the cash symbol clears a stored security rather
    /// than keeping it: the repair path for rows already written with a minted
    /// "$CASH" asset (#1335), and the reason an omitted asset is not enough.
    #[tokio::test]
    async fn test_update_with_cash_symbol_clears_a_stored_cash_security() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-1", "USD"));

        let mut existing = create_stored_activity("withdrawal-1", "acc-1", Some("minted-cash"));
        existing.activity_type = "WITHDRAWAL".to_string();
        existing.quantity = None;
        existing.unit_price = None;
        existing.amount = Some(dec!(25));
        activity_repository.add_activity(existing);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let mut update = create_test_activity_update(
            "withdrawal-1",
            "acc-1",
            Some(AssetResolutionInput {
                symbol: Some("$CASH-USD".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "WITHDRAWAL".to_string();
        update.quantity = Some(None);
        update.unit_price = Some(None);
        update.amount = Some(Some(dec!(25)));

        let updated = activity_service
            .update_activity(update)
            .await
            .expect("a cash-symbol update should succeed");
        assert_eq!(updated.asset_id, None);
    }

    fn cash_symbol_update_service(
        existing: Activity,
    ) -> (
        ActivityService,
        Arc<MockActivityRepository>,
        Arc<MockAssetService>,
    ) {
        let accounts = Arc::new(MockAccountService::new());
        accounts.add_account(create_test_account("acc-1", "USD"));
        let repository = Arc::new(MockActivityRepository::new());
        repository.add_activity(existing);
        let assets = Arc::new(MockAssetService::new());
        let service = ActivityService::new(
            repository.clone(),
            accounts,
            assets.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, repository, assets)
    }

    async fn save_cash_symbol_update(
        service: &ActivityService,
        update: ActivityUpdate,
        bulk: bool,
    ) -> Activity {
        if bulk {
            let result = service
                .bulk_mutate_activities(ActivityBulkMutationRequest {
                    creates: vec![],
                    updates: vec![update],
                    delete_ids: vec![],
                })
                .await
                .expect("bulk update should succeed");
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            result.updated.into_iter().next().expect("updated row")
        } else {
            service
                .update_activity(update)
                .await
                .expect("single update")
        }
    }

    #[tokio::test]
    async fn cash_symbol_updates_preserve_currency_and_final_amount() {
        for bulk in [false, true] {
            for (symbol, currency, expected_currency) in [
                ("$CASH-EUR", "", "EUR"),
                (" cash:eur ", " ", "EUR"),
                ("$CASH-EUR", "USD", "USD"),
            ] {
                let mut existing =
                    create_stored_activity("transfer-1", "acc-1", Some("minted-cash"));
                existing.activity_type = "TRANSFER_OUT".to_string();
                // The stored amount is a user-entered total, not quantity x price.
                existing.amount = Some(dec!(75));
                let (service, _, assets) = cash_symbol_update_service(existing);
                let events = MockDomainEventSink::new();
                let service = service.with_event_sink(Arc::new(events.clone()));
                let mut update = create_test_activity_update(
                    "transfer-1",
                    "acc-1",
                    Some(AssetResolutionInput {
                        symbol: Some(symbol.to_string()),
                        ..Default::default()
                    }),
                    currency,
                );
                update.activity_type = "TRANSFER_OUT".to_string();
                update.quantity = Some(Some(dec!(2)));
                update.unit_price = None;
                update.amount = None;

                let saved = save_cash_symbol_update(&service, update, bulk).await;
                assert_eq!(saved.asset_id, None);
                assert_eq!(saved.currency, expected_currency);
                assert_eq!(saved.amount, Some(dec!(75)));
                assert!(assets.get_assets().unwrap().is_empty());
                assert_eq!(assets.resolve_import_asset_call_count(), 0);
                let emitted = events.events();
                assert_eq!(emitted.len(), 1);
                match &emitted[0] {
                    DomainEvent::ActivitiesChanged {
                        account_ids,
                        asset_ids,
                        currencies,
                        ..
                    } => {
                        assert_eq!(account_ids, &["acc-1".to_string()]);
                        assert_eq!(asset_ids, &["minted-cash".to_string()]);
                        assert!(currencies.contains(&"USD".to_string()));
                        assert!(currencies.contains(&expected_currency.to_string()));
                    }
                    event => panic!("unexpected event: {event:?}"),
                }
            }
        }
    }

    #[tokio::test]
    async fn cash_symbol_creates_infer_currency_without_live_asset_resolution() {
        for mode in ["single", "save", "import", "sync"] {
            for (symbol, currency, expected_currency) in [
                ("$cash-eur", "", "EUR"),
                (" CASH_EUR ", "", "EUR"),
                ("CASH:EUR", "USD", "USD"),
                // is_cash_symbol uppercases before checking the currency.
                // Such UTF-8 input must not panic during extraction.
                ("CASH-ııı", "USD", "USD"),
            ] {
                let accounts = Arc::new(MockAccountService::new());
                let account = create_test_account("acc-1", "USD");
                accounts.add_account(account.clone());
                let assets = Arc::new(MockAssetService::new());
                let service = ActivityService::new(
                    Arc::new(MockActivityRepository::new()),
                    accounts,
                    assets.clone(),
                    Arc::new(MockFxService::new()),
                    Arc::new(MockQuoteService),
                );
                let activity = NewActivity {
                    asset: Some(AssetResolutionInput {
                        symbol: Some(symbol.to_string()),
                        ..Default::default()
                    }),
                    ..create_test_cash_create("cash-1", "acc-1", "DEPOSIT", currency)
                };
                if mode == "single" {
                    let saved = service.create_activity(activity).await.unwrap();
                    assert_eq!(saved.asset_id, None);
                    assert_eq!(saved.currency, expected_currency);
                } else {
                    let result = match mode {
                        "save" => {
                            service
                                .prepare_activities_for_save(vec![activity], &account)
                                .await
                        }
                        "import" => {
                            service
                                .prepare_activities_for_import(vec![activity], &account)
                                .await
                        }
                        _ => {
                            service
                                .prepare_activities_for_sync(vec![activity], &account)
                                .await
                        }
                    }
                    .unwrap();
                    assert!(result.errors.is_empty(), "{:?}", result.errors);
                    assert_eq!(result.prepared.len(), 1);
                    let saved = &result.prepared[0].activity;
                    assert_eq!(saved.get_symbol_id(), None);
                    assert_eq!(saved.currency, expected_currency);
                }
                assert!(assets.get_assets().unwrap().is_empty());
                assert_eq!(assets.resolve_import_asset_call_count(), 0);
            }
        }
    }

    #[tokio::test]
    async fn cash_symbol_updates_respect_preserved_asset_backed_subtypes() {
        for bulk in [false, true] {
            for (activity_type, subtype) in [
                ("INTEREST", "STAKING_REWARD"),
                ("ADJUSTMENT", "OPTION_EXPIRY"),
                ("ADJUSTMENT", "RETURN_OF_CAPITAL"),
                ("ADJUSTMENT", "NOTIONAL_DISTRIBUTION"),
            ] {
                let mut existing = create_stored_activity("income-1", "acc-1", Some("asset-1"));
                existing.activity_type = activity_type.to_string();
                existing.subtype = Some(subtype.to_string());
                let (service, _, _) = cash_symbol_update_service(existing);
                let mut update = create_test_activity_update(
                    "income-1",
                    "acc-1",
                    Some(AssetResolutionInput {
                        symbol: Some("$CASH-USD".to_string()),
                        ..Default::default()
                    }),
                    "USD",
                );
                update.activity_type = activity_type.to_string();
                update.subtype = None;
                update.quantity = None;
                update.unit_price = None;
                update.amount = None;

                let saved = save_cash_symbol_update(&service, update, bulk).await;
                assert_eq!(saved.subtype.as_deref(), Some(subtype));
                assert!(
                    saved.asset_id.is_some(),
                    "{subtype} must remain asset-backed"
                );
            }
        }
    }

    #[tokio::test]
    async fn cash_symbol_updates_allow_explicit_subtype_clear() {
        for bulk in [false, true] {
            let mut existing = create_stored_activity("income-1", "acc-1", Some("asset-1"));
            existing.activity_type = "INTEREST".to_string();
            existing.subtype = Some("STAKING_REWARD".to_string());
            let (service, _, assets) = cash_symbol_update_service(existing);
            let mut update = create_test_activity_update(
                "income-1",
                "acc-1",
                Some(AssetResolutionInput {
                    symbol: Some("$CASH-USD".to_string()),
                    ..Default::default()
                }),
                "USD",
            );
            update.activity_type = "INTEREST".to_string();
            update.subtype = Some(String::new());
            update.quantity = Some(None);
            update.unit_price = Some(None);
            update.amount = None;

            let saved = save_cash_symbol_update(&service, update, bulk).await;
            assert_eq!(saved.subtype, None);
            assert_eq!(saved.asset_id, None);
            assert_eq!(saved.amount, Some(dec!(100)));
            assert!(assets.get_assets().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn cash_symbol_updates_reject_missing_final_cash_before_writing() {
        for bulk in [false, true] {
            let mut existing = create_stored_activity("transfer-1", "acc-1", Some("minted-cash"));
            existing.activity_type = "TRANSFER_OUT".to_string();
            existing.quantity = None;
            existing.unit_price = None;
            existing.amount = None;
            let (service, repository, assets) = cash_symbol_update_service(existing);
            let mut update = create_test_activity_update(
                "transfer-1",
                "acc-1",
                Some(AssetResolutionInput {
                    symbol: Some("$CASH-USD".to_string()),
                    ..Default::default()
                }),
                "USD",
            );
            update.activity_type = "TRANSFER_OUT".to_string();
            update.quantity = None;
            update.unit_price = None;
            update.amount = None;

            let error = if bulk {
                let result = service
                    .bulk_mutate_activities(ActivityBulkMutationRequest {
                        creates: vec![],
                        updates: vec![update],
                        delete_ids: vec![],
                    })
                    .await
                    .unwrap();
                assert!(result.updated.is_empty());
                assert_eq!(result.errors.len(), 1);
                result.errors[0].message.clone()
            } else {
                service
                    .update_activity(update)
                    .await
                    .expect_err("missing amount")
                    .to_string()
            };
            assert!(error.contains("require a final cash amount"), "{error}");
            assert_eq!(
                repository
                    .get_activity("transfer-1")
                    .unwrap()
                    .asset_id
                    .as_deref(),
                Some("minted-cash")
            );
            assert!(assets.get_assets().unwrap().is_empty());
        }
    }

    #[test]
    fn cash_symbol_update_preview_still_rejects_symbols_without_writes() {
        let mut existing = create_stored_activity("cash-1", "acc-1", None);
        existing.activity_type = "WITHDRAWAL".to_string();
        let (service, repository, assets) = cash_symbol_update_service(existing);
        let before = stored_snapshot(&repository);
        let mut update = create_test_activity_update(
            "cash-1",
            "acc-1",
            Some(AssetResolutionInput {
                symbol: Some("$CASH-EUR".to_string()),
                ..Default::default()
            }),
            "",
        );
        update.activity_type = "WITHDRAWAL".to_string();
        let error = service
            .preview_activity_update(update)
            .expect_err("symbols are not previewable");
        assert!(error.to_string().contains("not by symbol"));
        assert_eq!(stored_snapshot(&repository), before);
        assert!(assets.get_assets().unwrap().is_empty());
        assert_eq!(assets.resolve_import_asset_call_count(), 0);
    }

    #[tokio::test]
    async fn test_bulk_update_clears_existing_subtype_when_explicitly_cleared() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "ETH",
            "ETH",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));

        let mut existing = create_stored_activity("staking-1", "acc-1", Some("ETH"));
        existing.activity_type = "INTEREST".to_string();
        existing.subtype = Some("STAKING_REWARD".to_string());
        existing.quantity = Some(dec!(1));
        existing.unit_price = Some(dec!(100));
        existing.amount = Some(dec!(100));
        activity_repository.add_activity(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let mut update = create_test_activity_update(
            "staking-1",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("ETH".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "DIVIDEND".to_string();
        update.subtype = Some(String::new());
        update.quantity = None;
        update.unit_price = None;
        update.amount = Some(Some(dec!(100)));

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .expect("bulk update should succeed");

        assert!(result.errors.is_empty());
        assert_eq!(result.updated.len(), 1);
        assert_eq!(result.updated[0].activity_type, "DIVIDEND");
        assert_eq!(result.updated[0].subtype, None);
    }

    #[tokio::test]
    async fn test_bulk_update_preserves_provider_subtype_label_when_omitted() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "AAPL_OPT",
            "AAPL251219C00200000",
            None,
            Some(InstrumentType::Option),
            "USD",
        ));

        let mut existing = create_stored_activity("option-1", "acc-1", Some("AAPL_OPT"));
        existing.activity_type = "BUY".to_string();
        existing.subtype = Some("BUY_TO_OPEN".to_string());
        activity_repository.add_activity(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let mut update = create_test_activity_update(
            "option-1",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("AAPL_OPT".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "BUY".to_string();
        update.subtype = None;
        update.quantity = None;
        update.unit_price = None;
        update.amount = None;

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .expect("bulk update should succeed");

        assert!(result.errors.is_empty());
        assert_eq!(result.updated.len(), 1);
        assert_eq!(result.updated[0].subtype.as_deref(), Some("BUY_TO_OPEN"));
    }

    #[tokio::test]
    async fn test_bulk_update_rejects_asset_backed_subtype_without_quantity() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "ETH",
            "ETH",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));

        let mut existing = create_stored_activity("interest-1", "acc-1", Some("ETH"));
        existing.activity_type = "INTEREST".to_string();
        existing.subtype = None;
        existing.quantity = None;
        existing.unit_price = None;
        existing.amount = Some(dec!(25));
        activity_repository.add_activity(existing);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let mut update = create_test_activity_update(
            "interest-1",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("ETH".to_string()),
                ..Default::default()
            }),
            "USD",
        );
        update.activity_type = "INTEREST".to_string();
        update.subtype = Some("STAKING_REWARD".to_string());
        update.quantity = None;
        update.unit_price = Some(Some(dec!(100)));
        update.amount = Some(Some(dec!(100)));

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .expect("bulk mutation should return structured errors");

        assert_eq!(result.updated.len(), 0);
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].action, "update");
        assert!(
            result.errors[0]
                .message
                .contains("Asset-backed income activities require a positive quantity"),
            "unexpected error: {}",
            result.errors[0].message
        );
    }

    /// Test: When activity currency, asset currency, and account currency are all the same,
    /// no FX pair should be registered
    #[tokio::test]
    async fn test_no_fx_pair_registered_when_all_currencies_match() {
        // Setup
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        // Create account with USD currency
        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Create asset with USD currency (same as account)
        let asset = create_test_asset("AAPL", "USD");
        asset_service.add_asset(asset);

        // Create the activity service
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service.clone(),
            quote_service,
        );

        // Create activity with USD currency (same as account and asset)
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("AAPL".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(150)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        // Execute
        let result = activity_service.create_activity(new_activity).await;

        // Assert
        assert!(result.is_ok());

        // Check that no FX pair was registered
        let registered_pairs = fx_service.get_registered_pairs();

        assert!(
            registered_pairs.is_empty(),
            "Expected no FX pairs to be registered. Registered pairs: {:?}",
            registered_pairs
        );
    }

    // ==========================================================================
    // resolve_asset_id() and infer_asset_kind() Tests (via create_activity)
    // ==========================================================================

    /// Test: When symbol + exchange_mic are provided, finds existing asset by instrument fields
    #[tokio::test]
    async fn test_resolve_asset_id_with_symbol_and_exchange() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "aapl-uuid",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("AAPL".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(150)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("aapl-uuid".to_string()),
            "Should find existing asset by instrument fields"
        );
    }

    /// Test: When symbol is provided without exchange, generates SEC:SYMBOL:UNKNOWN
    #[tokio::test]
    async fn test_resolve_asset_id_symbol_without_exchange() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "tsla-uuid",
            "TSLA",
            None,
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("TSLA".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(5)),
            unit_price: Some(dec!(200)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("tsla-uuid".to_string()),
            "Should find existing asset by instrument symbol"
        );
    }

    #[tokio::test]
    async fn test_create_rejects_new_equity_without_requested_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-missing-quote".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("NFLX".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_mode: Some("MARKET".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(500)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_err());
        let error = result.err().unwrap().to_string();
        assert!(
            error.contains("Quote currency is required"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn test_create_rejects_staking_reward_without_symbol_or_asset_id() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "CAD"));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("staking-reward-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: None,
            activity_type: "INTEREST".to_string(),
            subtype: Some("STAKING_REWARD".to_string()),
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(0.25)),
            unit_price: Some(dec!(4000)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_err());
        let error = result.err().unwrap().to_string();
        assert!(
            error.contains("Asset-backed activities need either asset_id or symbol"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn test_create_canonicalizes_case_insensitive_subtype() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "ETH",
            "ETH",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let activity = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("staking-reward-lowercase".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("ETH".to_string()),
                    ..Default::default()
                }),
                activity_type: "INTEREST".to_string(),
                subtype: Some("staking_reward".to_string()),
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(0.25)),
                unit_price: Some(dec!(4000)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(1000)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("lowercase subtype should save");

        assert_eq!(activity.subtype.as_deref(), Some("STAKING_REWARD"));
    }

    #[tokio::test]
    async fn test_create_asset_backed_income_normalizes_negative_values_before_validation() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "ETH",
            "ETH",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let activity = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("staking-reward-negative".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("ETH".to_string()),
                    ..Default::default()
                }),
                activity_type: "INTEREST".to_string(),
                subtype: Some("STAKING_REWARD".to_string()),
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(-0.25)),
                unit_price: Some(dec!(-4000)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(-1000)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("negative provider-style signs should normalize before validation");

        assert_eq!(activity.quantity, Some(dec!(0.25)));
        assert_eq!(activity.unit_price, Some(dec!(4000)));
        assert_eq!(activity.amount, Some(dec!(1000)));
    }

    #[tokio::test]
    async fn test_sync_prepare_canonicalizes_provider_position_subtype_label() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("AAPL_OPT", "USD"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("option-buy".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("AAPL_OPT".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: Some("BUY_TO_OPEN".to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(1)),
                    unit_price: Some(dec!(100)),
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(100)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("option-buy".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should canonicalize provider position subtype labels");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        assert_eq!(
            result.prepared[0].activity.subtype.as_deref(),
            Some("POSITION_OPEN")
        );
    }

    #[tokio::test]
    async fn test_import_prepare_normalizes_minor_currency_tax() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("SEC:AZN:XLON", "GBp"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_import(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("gbp-tax-import".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("SEC:AZN:XLON".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "BUY".to_string(),
                    subtype: None,
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(10)),
                    unit_price: Some(dec!(14082)),
                    currency: "GBp".to_string(),
                    fee: Some(dec!(999)),
                    tax: Some(dec!(150)),
                    amount: Some(dec!(140820)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: None,
                    source_record_id: None,
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("import preparation should normalize minor currency values");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.prepared.len(), 1);

        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.currency, "GBP");
        assert_eq!(prepared.unit_price, Some(dec!(140.82)));
        // The normalized amount matches the derived gross exactly, so the
        // writer converts it to final: 1408.20 + 9.99 + 1.50.
        assert_eq!(prepared.amount, Some(dec!(1419.69)));
        assert_eq!(prepared.fee, Some(dec!(9.99)));
        assert_eq!(prepared.tax, Some(dec!(1.50)));
    }

    #[tokio::test]
    async fn test_sync_prepare_preserves_incomplete_asset_backed_subtype_for_review() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account.clone());

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("staking-cash-only".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: None,
                    activity_type: "INTEREST".to_string(),
                    subtype: Some("STAKING_REWARD".to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: None,
                    unit_price: None,
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(25)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("staking-cash-only".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should keep broker rows for review");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.activity_type, "INTEREST");
        assert_eq!(prepared.subtype.as_deref(), Some("STAKING_REWARD"));
        assert_eq!(prepared.amount, Some(dec!(25)));
        assert_eq!(prepared.quantity, None);
        assert_eq!(prepared.needs_review, Some(true));
        assert_eq!(prepared.status, Some(ActivityStatus::Draft));
    }

    #[tokio::test]
    async fn test_sync_prepare_preserves_zero_value_staking_reward_subtype_for_review() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset_with_instrument(
            "SOL",
            "SOL",
            None,
            Some(InstrumentType::Crypto),
            "CAD",
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("activity-staking-sol".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: Some(AssetResolutionInput {
                        id: Some("SOL".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "INTEREST".to_string(),
                    subtype: Some("STAKING_REWARD".to_string()),
                    activity_date: "2024-06-04".to_string(),
                    quantity: Some(dec!(0.000000329)),
                    unit_price: Some(dec!(0)),
                    currency: "CAD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(0)),
                    status: None,
                    notes: Some("SOL Staking Reward".to_string()),
                    fx_rate: None,
                    metadata: None,
                    needs_review: Some(false),
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("c243110e-9bac-581d-b2d7-0c490ee06870".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should keep zero-value staking rewards for review");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0];
        assert_eq!(prepared.resolved_asset_id.as_deref(), Some("SOL"));
        assert_eq!(prepared.activity.subtype.as_deref(), Some("STAKING_REWARD"));
        assert_eq!(prepared.activity.quantity, Some(dec!(0.000000329)));
        assert_eq!(prepared.activity.unit_price, Some(dec!(0)));
        assert_eq!(prepared.activity.amount, Some(dec!(0)));
        assert_eq!(prepared.activity.needs_review, Some(true));
        assert_eq!(prepared.activity.status, Some(ActivityStatus::Draft));
    }

    #[tokio::test]
    async fn test_sync_prepare_keeps_unresolved_asset_backed_income_for_review() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account.clone());

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("staking-invalid-symbol".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: Some(AssetResolutionInput {
                        symbol: Some("$FOO".to_string()),
                        ..Default::default()
                    }),
                    activity_type: "INTEREST".to_string(),
                    subtype: Some("STAKING_REWARD".to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: Some(dec!(2)),
                    unit_price: Some(dec!(12.50)),
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: None,
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("staking-invalid-symbol".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should not drop unresolved broker rows");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        let prepared = &result.prepared[0];
        assert_eq!(prepared.resolved_asset_id, None);
        assert_eq!(prepared.activity.subtype.as_deref(), Some("STAKING_REWARD"));
        assert_eq!(prepared.activity.amount, Some(dec!(25.00)));
        assert_eq!(prepared.activity.needs_review, Some(true));
        assert_eq!(prepared.activity.status, Some(ActivityStatus::Draft));
    }

    #[tokio::test]
    async fn test_sync_prepare_keeps_mismatched_asset_backed_subtype_as_metadata() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account.clone());

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("interest-drip-label".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: None,
                    activity_type: "INTEREST".to_string(),
                    subtype: Some("DRIP".to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: None,
                    unit_price: None,
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(25)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("interest-drip-label".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should keep mismatched subtype as inert metadata");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        assert_eq!(result.prepared[0].activity.subtype.as_deref(), Some("DRIP"));
        assert_eq!(result.prepared[0].activity.needs_review, None);
        assert_eq!(result.prepared[0].activity.status, None);
    }

    #[tokio::test]
    async fn test_sync_prepare_keeps_known_mismatched_subtype_as_metadata() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account.clone());

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .prepare_activities_for_sync(
                vec![NewActivity {
                    payee: None,
                    description: None,
                    id: Some("credit-staking-label".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: None,
                    activity_type: "CREDIT".to_string(),
                    subtype: Some("STAKING_REWARD".to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: None,
                    unit_price: None,
                    currency: "USD".to_string(),
                    fee: Some(dec!(0)),
                    tax: None,
                    amount: Some(dec!(25)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: Some("SNAPTRADE".to_string()),
                    source_record_id: Some("credit-staking-label".to_string()),
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                }],
                &account,
            )
            .await
            .expect("sync preparation should keep mismatched subtype as inert metadata");

        assert!(result.errors.is_empty());
        assert_eq!(result.prepared.len(), 1);
        assert_eq!(
            result.prepared[0].activity.subtype.as_deref(),
            Some("STAKING_REWARD")
        );
        assert_eq!(result.prepared[0].activity.needs_review, None);
        assert_eq!(result.prepared[0].activity.status, None);
    }

    #[tokio::test]
    async fn test_bulk_create_rejects_new_equity_without_requested_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let request = ActivityBulkMutationRequest {
            creates: vec![NewActivity {
                payee: None,
                description: None,
                id: Some("temp-1".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("NVDA".to_string()),
                    exchange_mic: Some("XNAS".to_string()),
                    instrument_type: Some("EQUITY".to_string()),
                    quote_mode: Some("MARKET".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(100)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(100)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            }],
            updates: vec![],
            delete_ids: vec![],
        };

        let result = activity_service
            .bulk_mutate_activities(request)
            .await
            .unwrap();
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].action, "create");
        assert!(
            result.errors[0]
                .message
                .contains("Quote currency is required"),
            "unexpected error: {}",
            result.errors[0].message
        );
    }

    /// Test: For NEW activities, symbol takes priority over asset_id to ensure canonical ID generation
    /// This is intentional - for new activities we always want canonical IDs
    #[tokio::test]
    async fn test_resolve_asset_id_backward_compatibility() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "aapl-uuid-2",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("IGNORED".to_string()), // Should be ignored when symbol is provided
                symbol: Some("AAPL".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(150)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("aapl-uuid-2".to_string()),
            "Symbol + exchange_mic should find existing asset, ignoring provided asset_id"
        );
    }

    #[tokio::test]
    async fn test_update_stale_asset_id_with_changed_mic_rebinds_to_matching_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:FBTC:NEOE",
            "FBTC",
            Some("NEOE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:FBTC:XTSE",
            "FBTC",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));
        activity_repository.add_activity(create_stored_activity(
            "activity-fbtc",
            "acc-1",
            Some("SEC:FBTC:NEOE"),
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let update = create_test_activity_update(
            "activity-fbtc",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("SEC:FBTC:NEOE".to_string()),
                symbol: Some("FBTC".to_string()),
                exchange_mic: Some("XTSE".to_string()),
                quote_ccy: Some("CAD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                ..Default::default()
            }),
            "CAD",
        );

        let updated = activity_service
            .update_activity(update)
            .await
            .expect("update should rebind to matching MIC asset");

        assert_eq!(updated.asset_id.as_deref(), Some("SEC:FBTC:XTSE"));
    }

    #[tokio::test]
    async fn test_update_stale_crypto_quote_ccy_rebinds_to_matching_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "CRYPTO:BTC:USD",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "CRYPTO:BTC:EUR",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "EUR",
        ));
        activity_repository.add_activity(create_stored_activity(
            "activity-btc",
            "acc-1",
            Some("CRYPTO:BTC:USD"),
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let update = create_test_activity_update(
            "activity-btc",
            "acc-1",
            Some(AssetResolutionInput {
                id: Some("CRYPTO:BTC:USD".to_string()),
                symbol: Some("BTC".to_string()),
                quote_ccy: Some("EUR".to_string()),
                instrument_type: Some("CRYPTO".to_string()),
                ..Default::default()
            }),
            "EUR",
        );

        let updated = activity_service
            .update_activity(update)
            .await
            .expect("update should rebind to matching crypto quote currency asset");

        assert_eq!(updated.asset_id.as_deref(), Some("CRYPTO:BTC:EUR"));
    }

    #[tokio::test]
    async fn test_create_id_only_missing_asset_errors() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-missing-asset".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("missing-asset".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let error = activity_service
            .create_activity(new_activity)
            .await
            .expect_err("id-only missing asset should fail")
            .to_string();

        assert!(
            error.contains("Asset not found"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn test_create_matching_id_and_identity_keeps_id_without_duplicate_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:AAPL:XNAS",
            "AAPL",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-aapl".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:AAPL:XNAS".to_string()),
                symbol: Some("AAPL".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                quote_ccy: Some("USD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let created = activity_service
            .create_activity(new_activity)
            .await
            .expect("matching id + identity should create activity");

        assert_eq!(created.asset_id.as_deref(), Some("SEC:AAPL:XNAS"));
        assert_eq!(asset_service.get_assets().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_create_crypto_pair_with_other_pair_id_drops_the_id() {
        // A `BTC-EUR` row carrying the id of a stored BTC/USD asset names
        // another pair: the id is not kept.
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-btc",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        ));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("activity-btc-eur".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("asset-btc".to_string()),
                    symbol: Some("BTC-EUR".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(10)),
                currency: "EUR".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: None,
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("create BTC-EUR activity");

        assert_ne!(created.asset_id.as_deref(), Some("asset-btc"));
        let asset = asset_service
            .get_asset_by_id(created.asset_id.as_deref().expect("asset id"))
            .expect("created asset");
        assert_eq!(asset.quote_ccy, "EUR");
    }

    /// The save path is where a synced activity's asset identity is really decided,
    /// so the share-class rule has to hold here and not only in canonicalization.
    /// `ZAAA.F` on Cboe Canada is BMO's currency-hedged unit class and `.F` is
    /// Yahoo's Frankfurt suffix; both candidate rows are seeded, and the unhedged
    /// `ZAAA` is the one this used to bind to.
    #[tokio::test]
    async fn test_create_keeps_a_share_class_the_supplied_venue_contradicts() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:ZAAA.F:NEOE",
            "ZAAA.F",
            Some("NEOE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:ZAAA:NEOE",
            "ZAAA",
            Some("NEOE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-zaaa".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("ZAAA.F".to_string()),
                exchange_mic: Some("NEOE".to_string()),
                quote_ccy: Some("CAD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-07-30".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(29.48)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(294.8)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let created = activity_service
            .create_activity(new_activity)
            .await
            .expect("hedged unit class should save");

        assert_eq!(created.asset_id.as_deref(), Some("SEC:ZAAA.F:NEOE"));
    }

    /// The same path, on the venue the suffix agrees with: `SHOP.TO` with XTSE is an
    /// ordinary exchange suffix and must still be stripped off the ticker.
    #[tokio::test]
    async fn test_create_still_strips_a_suffix_the_supplied_venue_agrees_with() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:SHOP:XTSE",
            "SHOP",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "SEC:SHOP.TO:XTSE",
            "SHOP.TO",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-shop".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("SHOP.TO".to_string()),
                exchange_mic: Some("XTSE".to_string()),
                quote_ccy: Some("CAD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-07-30".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let created = activity_service
            .create_activity(new_activity)
            .await
            .expect("suffixed symbol on its own venue should save");

        assert_eq!(created.asset_id.as_deref(), Some("SEC:SHOP:XTSE"));
    }

    #[tokio::test]
    async fn test_create_id_lookup_transient_error_is_not_swallowed() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        asset_service.set_get_asset_by_id_error(
            "Asset not found lookup failed: database temporarily unavailable",
        );

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-transient".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:AAPL:XNAS".to_string()),
                symbol: Some("AAPL".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                quote_ccy: Some("USD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let error = activity_service
            .create_activity(new_activity)
            .await
            .expect_err("transient get_asset_by_id error should fail")
            .to_string();

        assert!(
            error.contains("database temporarily unavailable"),
            "unexpected error: {error}"
        );
    }

    /// Test: Cash activity (DEPOSIT) generates CASH:{currency} asset ID
    #[tokio::test]
    async fn test_resolve_asset_id_cash_deposit_no_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id, None,
            "DEPOSIT should have no asset_id (cash activities have no asset in v2)"
        );
    }

    #[tokio::test]
    async fn test_cash_adjustment_without_asset_can_be_saved() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("cash-adjustment".to_string()),
                account_id: "acc-1".to_string(),
                asset: None,
                activity_type: "ADJUSTMENT".to_string(),
                subtype: Some("CASH_SWEEP".to_string()),
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Decimal::ZERO),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect("cash-style adjustments should not require an asset");

        assert_eq!(created.asset_id, None);
        assert_eq!(created.subtype.as_deref(), Some("CASH_SWEEP"));
        assert_eq!(created.amount, Some(Decimal::ZERO));
    }

    #[tokio::test]
    async fn test_option_expiry_adjustment_without_asset_is_rejected() {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let error = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("option-expiry".to_string()),
                account_id: "acc-1".to_string(),
                asset: None,
                activity_type: "ADJUSTMENT".to_string(),
                subtype: Some("OPTION_EXPIRY".to_string()),
                activity_date: "2024-01-15".to_string(),
                quantity: Some(Decimal::ONE),
                unit_price: Some(Decimal::ZERO),
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Decimal::ZERO),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .expect_err("option expiry still requires an asset");

        assert!(error.to_string().contains("asset_id or symbol"));
    }

    #[tokio::test]
    async fn test_cost_basis_adjustment_without_asset_is_rejected() {
        for subtype in ["RETURN_OF_CAPITAL", "NOTIONAL_DISTRIBUTION"] {
            let account_service = Arc::new(MockAccountService::new());
            account_service.add_account(create_test_account("acc-1", "USD"));
            let activity_service = ActivityService::new(
                Arc::new(MockActivityRepository::new()),
                account_service,
                Arc::new(MockAssetService::new()),
                Arc::new(MockFxService::new()),
                Arc::new(MockQuoteService),
            );

            let error = activity_service
                .create_activity(NewActivity {
                    payee: None,
                    description: None,
                    id: Some("cost-adjustment".to_string()),
                    account_id: "acc-1".to_string(),
                    asset: None,
                    activity_type: "ADJUSTMENT".to_string(),
                    subtype: Some(subtype.to_string()),
                    activity_date: "2024-01-15".to_string(),
                    quantity: None,
                    unit_price: None,
                    currency: "USD".to_string(),
                    fee: None,
                    tax: None,
                    amount: Some(dec!(12.5)),
                    status: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                    needs_review: None,
                    source_system: None,
                    source_record_id: None,
                    source_group_id: None,
                    idempotency_key: None,
                    import_run_id: None,
                })
                .await
                .expect_err("a cost basis adjustment moves an asset's cost");

            assert!(
                error.to_string().contains("asset_id or symbol"),
                "{subtype}: {error}"
            );
        }
    }

    /// Test: Cash activity (WITHDRAWAL) has no asset_id
    #[tokio::test]
    async fn test_resolve_asset_id_cash_withdrawal_no_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: None,
            activity_type: "WITHDRAWAL".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id, None,
            "WITHDRAWAL should have no asset_id (cash activities have no asset in v2)"
        );
    }

    #[tokio::test]
    async fn test_update_cash_adjustment_without_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "USD"));
        let mut existing = create_stored_activity("cash-adjustment", "acc-1", None);
        existing.activity_type = ACTIVITY_TYPE_ADJUSTMENT.to_string();
        existing.quantity = None;
        existing.unit_price = None;
        existing.amount = Some(dec!(25));
        activity_repository.add_activity(existing);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );
        let mut update = create_test_activity_update("cash-adjustment", "acc-1", None, "USD");
        update.activity_type = ACTIVITY_TYPE_ADJUSTMENT.to_string();
        update.quantity = Some(None);
        update.unit_price = Some(None);
        update.amount = Some(Some(dec!(30)));

        let updated = activity_service
            .update_activity(update)
            .await
            .expect("cash adjustment update should not require an asset");

        assert_eq!(updated.asset_id, None);
        assert_eq!(updated.amount, Some(dec!(30)));
    }

    /// Test: Non-cash activity (BUY) without symbol or asset_id fails
    #[tokio::test]
    async fn test_resolve_asset_id_buy_without_symbol_fails() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: None, // No asset info
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(150)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1500)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(
            result.is_err(),
            "BUY without symbol or asset_id should fail"
        );
    }

    /// Test: Crypto symbol (BTC) without exchange infers CRYPTO kind
    #[tokio::test]
    async fn test_infer_asset_kind_common_crypto_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Add crypto asset with instrument fields
        let asset = create_test_asset_with_instrument(
            "btc-uuid",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("BTC".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(50000)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(50000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("btc-uuid".to_string()),
            "BTC should match existing crypto asset"
        );
    }

    /// Test: Crypto pattern (BTC-USD) infers CRYPTO kind
    #[tokio::test]
    async fn test_infer_asset_kind_crypto_pattern() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Add crypto asset with normalized symbol (BTC-USD -> BTC)
        let asset = create_test_asset_with_instrument(
            "btc-uuid-2",
            "BTC",
            None,
            Some(InstrumentType::Crypto),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("BTC-USD".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(50000)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(50000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok(), "Expected Ok, got {:?}", result);

        let created = result.unwrap();
        // In v2, asset_id is a UUID. The BTC-USD symbol should be normalized to BTC
        // and matched against the existing crypto asset.
        assert!(
            created.asset_id.is_some(),
            "BTC-USD pattern should resolve to an asset"
        );
    }

    /// Test: Explicit kind input overrides inference
    #[tokio::test]
    async fn test_infer_asset_kind_explicit_input() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // BTC would normally be inferred as crypto, but we're forcing security with exchange_mic
        let asset = create_test_asset_with_instrument(
            "btc-equity-uuid",
            "BTC",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("BTC".to_string()),
                exchange_mic: Some("XNAS".to_string()),
                kind: Some("SECURITY".to_string()), // Explicit input
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(100)),
            unit_price: Some(dec!(50)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(5000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("btc-equity-uuid".to_string()),
            "Explicit SECURITY input with exchange should find existing equity asset"
        );
    }

    /// A custom asset of type "Other" bought in an account is held there, so it
    /// is an investment, not the alternative "Other" kind net worth adds on its
    /// own.
    #[tokio::test]
    async fn test_custom_other_asset_bought_in_an_account_is_an_investment() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        account_service.add_account(create_test_account("acc-1", "USD"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .create_activity(NewActivity {
                payee: None,
                description: None,
                id: Some("activity-1".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    symbol: Some("MYOTHER".to_string()),
                    kind: Some("OTHER".to_string()),
                    name: Some("My other thing".to_string()),
                    quote_mode: Some("MANUAL".to_string()),
                    quote_ccy: Some("USD".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(2)),
                unit_price: Some(dec!(75)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(150)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            })
            .await
            .unwrap();

        let asset_id = created.asset_id.unwrap();
        let asset = asset_service.get_asset_by_id(&asset_id).unwrap();
        assert_eq!(asset.kind, AssetKind::Investment);
    }

    /// Test: Exchange MIC presence forces Security kind
    #[tokio::test]
    async fn test_infer_asset_kind_exchange_mic_forces_security() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "eth-equity-uuid",
            "ETH",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // ETH would be inferred as crypto, but exchange_mic forces security
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("ETH".to_string()),
                exchange_mic: Some("XTSE".to_string()), // Has exchange = security
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(100)),
            unit_price: Some(dec!(30)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(3000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("eth-equity-uuid".to_string()),
            "Exchange MIC should match existing equity asset"
        );
    }

    /// Test: All cash activity types generate CASH:{currency} asset_id
    #[tokio::test]
    async fn test_all_cash_activity_types_no_asset() {
        let cash_types = [
            "DEPOSIT",
            "WITHDRAWAL",
            "INTEREST",
            "TAX",
            "FEE",
            "TRANSFER_IN",
            "TRANSFER_OUT",
        ];

        for activity_type in cash_types {
            let account_service = Arc::new(MockAccountService::new());
            let asset_service = Arc::new(MockAssetService::new());
            let fx_service = Arc::new(MockFxService::new());
            let activity_repository = Arc::new(MockActivityRepository::new());

            let account = create_test_account("acc-1", "USD");
            account_service.add_account(account);

            let quote_service = Arc::new(MockQuoteService);
            let activity_service = ActivityService::new(
                activity_repository.clone(),
                account_service,
                asset_service,
                fx_service,
                quote_service,
            );

            let new_activity = NewActivity {
                payee: None,
                description: None,
                id: Some(format!("activity-{}", activity_type)),
                account_id: "acc-1".to_string(),
                asset: None,
                activity_type: activity_type.to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(100)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            };

            let result = activity_service.create_activity(new_activity).await;
            assert!(
                result.is_ok(),
                "{} should succeed without asset_id",
                activity_type
            );

            let created = result.unwrap();
            assert_eq!(
                created.asset_id, None,
                "{} should have no asset_id (cash activities have no asset in v2)",
                activity_type
            );
        }
    }

    /// Test: Bulk mutation also registers FX pairs correctly
    #[tokio::test]
    async fn test_bulk_mutate_registers_fx_pair_for_asset_currency() {
        // Setup
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        // Create account with USD currency
        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Create asset with CHF currency
        let asset = create_test_asset("NESN", "CHF");
        asset_service.add_asset(asset);

        // Create the activity service
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service.clone(),
            quote_service,
        );

        // Create bulk mutation request
        let request = ActivityBulkMutationRequest {
            creates: vec![NewActivity {
                payee: None,
                description: None,
                id: Some("activity-1".to_string()),
                account_id: "acc-1".to_string(),
                asset: Some(AssetResolutionInput {
                    id: Some("NESN".to_string()),
                    ..Default::default()
                }),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: Some(dec!(10)),
                unit_price: Some(dec!(100)),
                currency: "USD".to_string(), // Same as account, different from asset
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(1000)),
                status: None,
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: None,
                source_system: None,
                source_record_id: None,
                source_group_id: None,
                idempotency_key: None,
                import_run_id: None,
            }],
            updates: vec![],
            delete_ids: vec![],
        };

        // Execute
        let result = activity_service.bulk_mutate_activities(request).await;

        // Assert
        assert!(result.is_ok());

        // Check that FX pair was registered for asset currency
        let registered_pairs = fx_service.get_registered_pairs();

        // Should have registered CHF/USD (from=CHF asset currency, to=USD account currency)
        // This creates FX:CHF:USD for converting CHF values to account's USD
        assert!(
            registered_pairs.contains(&("CHF".to_string(), "USD".to_string())),
            "Expected FX pair CHF/USD to be registered. Registered pairs: {:?}",
            registered_pairs
        );
    }

    #[tokio::test]
    async fn test_check_import_sets_quote_ccy_and_instrument_type_from_existing_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "azn-uuid",
            "AZN",
            Some("XLON"),
            Some(InstrumentType::Equity),
            "GBp",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "AZN".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(checked.instrument_type.as_deref(), Some("EQUITY"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBp"));
    }

    #[tokio::test]
    async fn test_check_import_uses_existing_asset_currency_when_import_currency_is_missing() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "kweb-uuid",
            "KWEB",
            Some("ARCX"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-06-30".to_string(),
            symbol: "KWEB".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(28.50)),
            currency: String::new(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(285)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("ARCX".to_string()),
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let checked = &result[0];
        assert_eq!(checked.asset_id.as_deref(), Some("kweb-uuid"));
        assert_eq!(checked.currency, "USD");
        assert_eq!(checked.quote_ccy.as_deref(), Some("USD"));
    }

    #[tokio::test]
    async fn test_check_import_preserves_explicit_import_currency_for_existing_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let asset = create_test_asset_with_instrument(
            "kweb-uuid",
            "KWEB",
            Some("ARCX"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-06-30".to_string(),
            symbol: "KWEB".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(28.50)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(285)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("ARCX".to_string()),
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let checked = &result[0];
        assert_eq!(checked.asset_id.as_deref(), Some("kweb-uuid"));
        assert_eq!(checked.currency, "CAD");
        assert_eq!(checked.quote_ccy.as_deref(), Some("USD"));
    }

    #[tokio::test]
    async fn test_check_import_uses_activity_currency_before_provider_quote_for_new_asset() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-06-30".to_string(),
            symbol: "VOD.L".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(28.50)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(285)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let checked = &result[0];
        assert_eq!(checked.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(checked.currency, "USD");
        assert_eq!(checked.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(
            checked
                .warnings
                .as_ref()
                .and_then(|warnings| warnings.get("_quote_ccy_fallback")),
            None
        );
    }

    #[tokio::test]
    async fn test_check_import_keeps_provider_quote_unit_when_activity_currency_is_major() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-06-30".to_string(),
            symbol: "VOD.L".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(28.50)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(285)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let checked = &result[0];
        assert_eq!(checked.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(checked.currency, "GBP");
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBp"));
        assert_eq!(
            checked
                .warnings
                .as_ref()
                .and_then(|warnings| warnings.get("_quote_ccy_fallback")),
            None
        );
    }

    #[tokio::test]
    async fn test_check_import_does_not_default_missing_currency_before_asset_resolution() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-06-30".to_string(),
            symbol: "VOD.L".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(28.50)),
            currency: String::new(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(285)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let batches = asset_service
            .resolve_import_asset_input_batches
            .lock()
            .unwrap();
        assert_eq!(batches[0][0].activity_currency, None);

        let checked = &result[0];
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBp"));
        assert_eq!(checked.currency, "USD");
    }

    // Regression for #1388. When the CSV has no currency column the review step
    // resolves the account currency, but the frontend keeps `currencySource:
    // "default"` and sends an empty currency on confirm. The import must fall back
    // to the account currency instead of persisting "", which later breaks FX
    // conversion ("" -> CAD) during valuation.
    #[tokio::test]
    async fn test_import_defaults_missing_currency_to_account_currency() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-1", "CAD"));
        asset_service.add_asset(create_test_asset_with_instrument(
            "asset-zfl",
            "ZFL",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let checked = activity_service
            .check_activities_import(vec![ActivityImport {
                payee: None,
                description: None,
                id: None,
                date: "2026-07-15".to_string(),
                symbol: "ZFL".to_string(),
                activity_type: "BUY".to_string(),
                quantity: Some(dec!(10)),
                unit_price: Some(dec!(120)),
                currency: String::new(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(1200)),
                comment: None,
                account_id: Some("acc-1".to_string()),
                account_name: None,
                symbol_name: None,
                exchange_mic: None,
                quote_ccy: None,
                instrument_type: None,
                quote_mode: None,
                provider_id: None,
                provider_symbol: None,
                errors: None,
                warnings: None,
                duplicate_of_id: None,
                duplicate_of_line_number: None,
                is_draft: false,
                is_valid: false,
                line_number: Some(1),
                fx_rate: None,
                subtype: None,
                asset_id: None,
                isin: None,
                force_import: false,
                is_external: None,
                source_group_id: None,
                charges: None,
                source_record_id: None,
                metadata: None,
            }])
            .await
            .expect("import check should succeed");

        // The review grid displays the account currency.
        assert_eq!(checked[0].currency, "CAD");

        // The confirm step strips it again because the row is still
        // `currencySource: "default"` (resolved currency == account currency).
        let mut confirmed = checked;
        confirmed[0].currency = String::new();

        let result = activity_service
            .import_activities(confirmed.clone())
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);

        let stored = activity_repository
            .get_activities()
            .expect("imported activity should be stored");
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0].currency, "CAD",
            "missing currency must fall back to the account currency, not persist as empty"
        );

        // The fallback has to happen before the idempotency key is built, otherwise
        // re-importing the same file silently duplicates the row.
        let reimport = activity_service
            .import_activities(confirmed)
            .await
            .expect("re-import should succeed");

        assert_eq!(reimport.summary.imported, 0);
        assert_eq!(reimport.summary.duplicates, 1);
        assert_eq!(
            activity_repository
                .get_activities()
                .expect("re-import should not insert")
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn test_check_import_does_not_resolve_reviewed_assets_again() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "ZFL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("BMO Long Federal Bond Index ETF".to_string()),
            exchange_mic: Some("XTSE".to_string()),
            quote_ccy: Some("CAD".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: Some("YAHOO".to_string()),
            provider_symbol: Some("ZFL.TO".to_string()),
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: true,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert!(checked.is_valid);
        assert_eq!(checked.symbol.as_str(), "ZFL");
        assert_eq!(
            checked.symbol_name.as_deref(),
            Some("BMO Long Federal Bond Index ETF")
        );
        assert_eq!(checked.exchange_mic.as_deref(), Some("XTSE"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("CAD"));
        assert_eq!(checked.instrument_type.as_deref(), Some("EQUITY"));
        assert_eq!(
            asset_service.resolve_import_asset_call_count(),
            0,
            "reviewed assets should not go back through import asset resolution"
        );
    }

    #[tokio::test]
    async fn test_check_import_keeps_same_symbol_rows_distinct_by_isin() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        asset_service.add_asset(create_test_asset_with_instrument_and_isin(
            "shop-nyse",
            "SHOP",
            Some("XNYS"),
            Some(InstrumentType::Equity),
            "USD",
            "CA82509L1076",
        ));
        asset_service.add_asset(create_test_asset_with_instrument_and_isin(
            "shop-nasdaq",
            "SHOP",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
            "CA82509L1077",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let imports = vec![
            ActivityImport {
                payee: None,
                description: None,
                id: None,
                date: "2024-01-15".to_string(),
                symbol: "SHOP".to_string(),
                activity_type: "BUY".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(100)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(100)),
                comment: None,
                account_id: Some("acc-1".to_string()),
                account_name: None,
                symbol_name: None,
                exchange_mic: None,
                quote_ccy: None,
                instrument_type: None,
                quote_mode: None,
                provider_id: None,
                provider_symbol: None,
                errors: None,
                warnings: None,
                duplicate_of_id: None,
                duplicate_of_line_number: None,
                is_draft: false,
                is_valid: true,
                line_number: Some(1),
                fx_rate: None,
                subtype: None,
                asset_id: None,
                isin: Some("ca82509l1076".to_string()),
                force_import: false,
                is_external: None,
                source_group_id: None,
                charges: None,
                source_record_id: None,
                metadata: None,
            },
            ActivityImport {
                payee: None,
                description: None,
                id: None,
                date: "2024-01-15".to_string(),
                symbol: "SHOP".to_string(),
                activity_type: "BUY".to_string(),
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(100)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(100)),
                comment: None,
                account_id: Some("acc-1".to_string()),
                account_name: None,
                symbol_name: None,
                exchange_mic: None,
                quote_ccy: None,
                instrument_type: None,
                quote_mode: None,
                provider_id: None,
                provider_symbol: None,
                errors: None,
                warnings: None,
                duplicate_of_id: None,
                duplicate_of_line_number: None,
                is_draft: false,
                is_valid: true,
                line_number: Some(2),
                fx_rate: None,
                subtype: None,
                asset_id: None,
                isin: Some("CA82509L1077".to_string()),
                force_import: false,
                is_external: None,
                source_group_id: None,
                charges: None,
                source_record_id: None,
                metadata: None,
            },
        ];

        let result = activity_service
            .check_activities_import(imports)
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].asset_id.as_deref(), Some("shop-nyse"));
        assert_eq!(result[0].exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(result[1].asset_id.as_deref(), Some("shop-nasdaq"));
        assert_eq!(result[1].exchange_mic.as_deref(), Some("XNAS"));
    }

    #[tokio::test]
    async fn test_check_import_keeps_same_symbol_rows_distinct_by_explicit_mic() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        asset_service.add_asset(create_test_asset_with_instrument(
            "shop-nyse",
            "SHOP",
            Some("XNYS"),
            Some(InstrumentType::Equity),
            "USD",
        ));
        asset_service.add_asset(create_test_asset_with_instrument(
            "shop-tsx",
            "SHOP",
            Some("XTSE"),
            Some(InstrumentType::Equity),
            "CAD",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let nyse = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "SHOP".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("XNYS".to_string()),
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };
        let mut tsx = nyse.clone();
        tsx.exchange_mic = Some("XTSE".to_string());
        tsx.line_number = Some(2);

        let result = activity_service
            .check_activities_import(vec![nyse, tsx])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 2);
        assert_eq!(result[0].asset_id.as_deref(), Some("shop-nyse"));
        assert_eq!(result[0].exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(result[1].asset_id.as_deref(), Some("shop-tsx"));
        assert_eq!(result[1].exchange_mic.as_deref(), Some("XTSE"));
    }

    #[tokio::test]
    async fn test_check_import_keeps_same_symbol_rows_distinct_by_provider_refs() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        let first = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "XAU".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: Some("METAL_PRICE_API".to_string()),
            provider_symbol: Some("XAU-1KG".to_string()),
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };
        let mut second = first.clone();
        second.provider_symbol = Some("XAU-OZ".to_string());
        second.line_number = Some(2);

        let result = activity_service
            .check_activities_import(vec![first, second])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 2);

        let batches = asset_service
            .resolve_import_asset_input_batches
            .lock()
            .unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].len(), 2);
        assert_ne!(
            batches[0][0].key, batches[0][1].key,
            "provider refs must be part of the import asset resolution cache key"
        );
        assert_eq!(batches[0][0].provider_symbol.as_deref(), Some("XAU-1KG"));
        assert_eq!(batches[0][1].provider_symbol.as_deref(), Some("XAU-OZ"));
    }

    #[tokio::test]
    async fn test_preview_import_assets_keeps_same_symbol_candidates_distinct_by_isin() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        asset_service.add_asset(create_test_asset_with_instrument_and_isin(
            "shop-nyse",
            "SHOP",
            Some("XNYS"),
            Some(InstrumentType::Equity),
            "USD",
            "CA82509L1076",
        ));
        asset_service.add_asset(create_test_asset_with_instrument_and_isin(
            "shop-nasdaq",
            "SHOP",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
            "CA82509L1077",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let preview = activity_service
            .preview_import_assets(vec![
                ImportAssetCandidate {
                    key: "shop-1".to_string(),
                    account_id: "acc-1".to_string(),
                    symbol: "SHOP".to_string(),
                    currency: Some("USD".to_string()),
                    instrument_type: None,
                    quote_ccy: None,
                    quote_mode: None,
                    exchange_mic: None,
                    isin: Some("ca82509l1076".to_string()),
                    provider_id: None,
                    provider_symbol: None,
                    name: None,
                },
                ImportAssetCandidate {
                    key: "shop-2".to_string(),
                    account_id: "acc-1".to_string(),
                    symbol: "SHOP".to_string(),
                    currency: Some("USD".to_string()),
                    instrument_type: None,
                    quote_ccy: None,
                    quote_mode: None,
                    exchange_mic: None,
                    isin: Some("CA82509L1077".to_string()),
                    provider_id: None,
                    provider_symbol: None,
                    name: None,
                },
            ])
            .await
            .expect("preview should succeed");

        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].status, ImportAssetPreviewStatus::ExistingAsset);
        assert_eq!(preview[0].asset_id.as_deref(), Some("shop-nyse"));
        assert_eq!(preview[1].status, ImportAssetPreviewStatus::ExistingAsset);
        assert_eq!(preview[1].asset_id.as_deref(), Some("shop-nasdaq"));
    }

    #[tokio::test]
    async fn test_preview_import_assets_returns_backend_review_symbol_for_suffix_mic() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "EUR");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let preview = activity_service
            .preview_import_assets(vec![ImportAssetCandidate {
                key: "msf-xetr".to_string(),
                account_id: "acc-1".to_string(),
                symbol: "MSF.DE".to_string(),
                currency: Some("EUR".to_string()),
                instrument_type: None,
                quote_ccy: None,
                quote_mode: None,
                exchange_mic: None,
                isin: None,
                provider_id: None,
                provider_symbol: None,
                name: None,
            }])
            .await
            .expect("preview should succeed");

        assert_eq!(preview.len(), 1);
        assert_eq!(
            preview[0].status,
            ImportAssetPreviewStatus::AutoResolvedNewAsset
        );
        assert_eq!(preview[0].review_symbol.as_deref(), Some("MSF.DE"));

        let draft = preview[0].draft.as_ref().expect("draft should be returned");
        assert_eq!(draft.display_code.as_deref(), Some("MSF"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("MSF"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XETR"));
    }

    #[tokio::test]
    async fn test_preview_import_assets_preserves_provider_refs() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        activity_service
            .preview_import_assets(vec![ImportAssetCandidate {
                key: "custom-provider".to_string(),
                account_id: "acc-1".to_string(),
                symbol: "XAU".to_string(),
                currency: Some("USD".to_string()),
                instrument_type: Some("EQUITY".to_string()),
                quote_ccy: Some("USD".to_string()),
                quote_mode: Some("MARKET".to_string()),
                exchange_mic: None,
                isin: None,
                provider_id: Some("METAL_PRICE_API".to_string()),
                provider_symbol: Some("XAU-1KG".to_string()),
                name: None,
            }])
            .await
            .expect("preview should succeed");

        let batches = asset_service
            .resolve_import_asset_input_batches
            .lock()
            .unwrap();
        let input = &batches[0][0];
        assert_eq!(input.provider_id.as_deref(), Some("METAL_PRICE_API"));
        assert_eq!(input.provider_symbol.as_deref(), Some("XAU-1KG"));
    }

    #[tokio::test]
    async fn test_check_import_uses_mic_currency_as_quote_ccy_fallback() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "AZN".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: String::new(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.instrument_type.as_deref(), Some("EQUITY"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBp"));
        assert!(
            checked
                .warnings
                .as_ref()
                .and_then(|w| w.get("_quote_ccy_fallback"))
                .is_some(),
            "Expected MIC fallback warning when quote_ccy is inferred from exchange"
        );
    }

    #[tokio::test]
    async fn test_check_import_prefers_symbol_suffix_over_provider_search_exchange() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "EUR");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "MSF.DE".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "EUR".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.symbol, "MSF");
        assert_eq!(checked.exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("EUR"));
    }

    #[tokio::test]
    async fn test_check_import_uses_asset_resolution_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VOD.L".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(70)),
            currency: "GBp".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(700)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        let checked = &result[0];
        assert_eq!(checked.symbol, "VOD");
        assert_eq!(checked.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBp"));
        assert!(
            checked
                .warnings
                .as_ref()
                .and_then(|w| w.get("_quote_ccy_fallback"))
                .is_none(),
            "resolved provider quote currency should not be reported as a MIC fallback"
        );
    }

    #[tokio::test]
    async fn test_check_import_preserves_share_class_dot_with_provider_result() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "BRK.B".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(3)),
            unit_price: Some(dec!(440)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1320)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.symbol, "BRK.B");
        assert_eq!(
            checked.symbol_name.as_deref(),
            Some("Berkshire Hathaway Inc.")
        );
        assert_eq!(checked.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("USD"));
    }

    #[tokio::test]
    async fn test_check_import_preserves_explicit_requested_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "AZN".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.instrument_type.as_deref(), Some("EQUITY"));
        assert_eq!(checked.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBP"));
    }

    #[tokio::test]
    async fn test_check_import_unknown_suffix_resolves_mic_and_prefers_provider_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // ".XC" suffix resolves to Cboe UK MIC and provider quote currency.
        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRPL.XC".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.exchange_mic.as_deref(), Some("BCXE"));
        assert_eq!(checked.quote_ccy.as_deref(), Some("GBP"));
        assert!(
            checked
                .warnings
                .as_ref()
                .and_then(|w| w.get("_quote_ccy_fallback"))
                .is_none(),
            "Provider quote currency should win over MIC fallback for VWRPL.XC"
        );
    }

    #[tokio::test]
    async fn test_check_import_allows_manual_quote_mode_without_mic() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "CUSTOM".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Custom Security".to_string()),
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            quote_mode: Some("MANUAL".to_string()),
            provider_id: None,
            provider_symbol: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert!(checked.is_valid);
        assert!(checked.errors.is_none());
        assert_eq!(checked.exchange_mic, None);
        assert_eq!(checked.quote_mode.as_deref(), Some("MANUAL"));
    }

    fn no_exchange_service() -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "INR"));
        ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    fn no_exchange_fund_import(symbol: &str, provider_id: Option<&str>) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-10-01".to_string(),
            symbol: symbol.to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(130)),
            currency: "INR".to_string(),
            fee: None,
            tax: None,
            amount: Some(dec!(1300)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("INR".to_string()),
            instrument_type: Some("MUTUALFUND".to_string()),
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            quote_mode: None,
            provider_id: provider_id.map(str::to_string),
            provider_symbol: provider_id.map(|_| symbol.to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    fn no_exchange_fund_candidate(symbol: &str, provider_id: Option<&str>) -> ImportAssetCandidate {
        ImportAssetCandidate {
            key: symbol.to_string(),
            account_id: "acc-1".to_string(),
            symbol: symbol.to_string(),
            currency: Some("INR".to_string()),
            instrument_type: Some("MUTUALFUND".to_string()),
            quote_ccy: Some("INR".to_string()),
            quote_mode: None,
            exchange_mic: None,
            isin: None,
            provider_id: provider_id.map(str::to_string),
            provider_symbol: provider_id.map(|_| symbol.to_string()),
            name: None,
        }
    }

    /// #2461: AMFI prices a fund by scheme code, without an exchange. A new
    /// fund the resolver reports as needing no exchange passes the check.
    #[tokio::test]
    async fn test_check_import_accepts_new_amfi_fund_without_exchange() {
        let service = no_exchange_service();
        for (symbol, provider_id) in [("120505", None), ("120505", Some("AMFI"))] {
            let result = service
                .check_activities_import(vec![no_exchange_fund_import(symbol, provider_id)])
                .await
                .expect("import check should succeed");

            let checked = &result[0];
            assert!(
                checked.is_valid,
                "{symbol} {provider_id:?}: {:?}",
                checked.errors
            );
            assert!(checked.errors.is_none(), "{symbol} {provider_id:?}");
            assert_eq!(checked.exchange_mic, None);
            assert!(checked
                .provider_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case("AMFI")));
        }
    }

    #[tokio::test]
    async fn test_check_import_rejects_new_equity_without_exchange_or_amfi() {
        let service = no_exchange_service();
        for (symbol, provider_id) in [
            ("UNLISTED", None),
            ("UNLISTED", Some("YAHOO")),
            ("UNLISTED", Some("METAL_PRICE_API")),
            ("UNLISTED", Some("custom-scraper")),
            // Naming AMFI isn't enough; the resolver must resolve it without an exchange.
            ("UNLISTED", Some("AMFI")),
        ] {
            let result = service
                .check_activities_import(vec![no_exchange_fund_import(symbol, provider_id)])
                .await
                .expect("import check should succeed");

            let checked = &result[0];
            assert!(!checked.is_valid, "{provider_id:?}");
            assert!(checked
                .errors
                .as_ref()
                .is_some_and(|errors| errors.contains_key("symbol")));
        }
    }

    #[tokio::test]
    async fn test_preview_import_assets_accepts_new_amfi_fund_without_exchange() {
        let service = no_exchange_service();
        let preview = service
            .preview_import_assets(vec![no_exchange_fund_candidate("120505", None)])
            .await
            .expect("preview should succeed");

        assert_eq!(
            preview[0].status,
            ImportAssetPreviewStatus::AutoResolvedNewAsset
        );
        assert_eq!(preview[0].resolution_source, "provider_resolution");
        assert!(preview[0].errors.is_none());
    }

    #[tokio::test]
    async fn test_preview_import_assets_flags_new_equity_without_exchange_or_amfi() {
        let service = no_exchange_service();
        let preview = service
            .preview_import_assets(vec![no_exchange_fund_candidate("UNLISTED", None)])
            .await
            .expect("preview should succeed");

        assert_eq!(preview[0].status, ImportAssetPreviewStatus::NeedsFixing);
        assert_eq!(preview[0].resolution_source, "missing_exchange");
    }

    #[tokio::test]
    async fn test_check_import_uses_existing_manual_asset_quote_mode() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Create an existing manual asset with EQUITY type
        let mut manual_asset = create_test_asset_with_instrument(
            "asset-custom",
            "CUSTOM",
            None,
            Some(InstrumentType::Equity),
            "USD",
        );
        manual_asset.quote_mode = QuoteMode::Manual;
        manual_asset.name = Some("Custom Security".to_string());
        manual_asset.instrument_key = Some("EQUITY:CUSTOM".to_string());
        asset_service.add_asset(manual_asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // Import activity for earlier created manual asset without `quote_mode` set
        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "CUSTOM".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(120)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1200)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];

        assert!(checked.is_valid);
        assert!(checked.errors.is_none() || checked.errors.as_ref().unwrap().is_empty());

        assert_eq!(checked.quote_mode.as_deref(), Some("MANUAL"));
        assert_eq!(checked.symbol_name.as_deref(), Some("Custom Security"));
        assert_eq!(checked.symbol, "CUSTOM");
        assert_eq!(checked.exchange_mic, None);
    }

    #[tokio::test]
    async fn test_check_import_crypto_input_clears_mic_and_uses_pair_quote_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "BTC-USD".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(65000)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(65000)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: Some("XTSE".to_string()),
            quote_ccy: None,
            instrument_type: Some("CRYPTO".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(checked.symbol, "BTC");
        assert_eq!(checked.instrument_type.as_deref(), Some("CRYPTO"));
        assert_eq!(checked.exchange_mic, None);
        assert_eq!(checked.quote_ccy.as_deref(), Some("USD"));
    }

    #[tokio::test]
    async fn test_import_rejects_unresolved_symbol_required_rows_without_rechecking() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let unresolved = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRPL.XC".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![unresolved])
            .await
            .expect("import should complete with validation feedback");

        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.skipped, 1);
        assert_eq!(result.activities.len(), 1);
        assert!(!result.activities[0].is_valid);
        let errors = result.activities[0]
            .errors
            .as_ref()
            .expect("expected import errors");
        assert!(errors.contains_key("quoteCcy"));
        assert!(errors.contains_key("instrumentType"));
        assert!(!errors.contains_key("exchangeMic"));
    }

    #[tokio::test]
    async fn test_import_rejects_cost_adjustments_without_asset_in_review_and_apply() {
        for subtype in [
            "RETURN_OF_CAPITAL",
            "Return of Capital",
            "NOTIONAL_DISTRIBUTION",
            "notional-distribution",
        ] {
            let account_service = Arc::new(MockAccountService::new());
            let account = create_test_account("acc-1", "USD");
            account_service.add_account(account.clone());
            let repository = Arc::new(MockActivityRepository::new());
            let service = ActivityService::new(
                repository.clone(),
                account_service,
                Arc::new(MockAssetService::new()),
                Arc::new(MockFxService::new()),
                Arc::new(MockQuoteService),
            );
            let row: ActivityImport = serde_json::from_value(json!({
                "date": "2024-01-15", "symbol": "", "activityType": "ADJUSTMENT",
                "currency": "USD", "amount": "20", "accountId": "acc-1",
                "isDraft": false, "isValid": true, "subtype": subtype
            }))
            .unwrap();
            let checked = service
                .check_activities_import(vec![row.clone()])
                .await
                .unwrap();
            assert!(!checked[0].is_valid, "{subtype}");
            assert!(checked[0].errors.as_ref().unwrap().contains_key("symbol"));
            let imported = service.import_activities(vec![row.clone()]).await.unwrap();
            assert!(!imported.summary.success, "{subtype}");
            assert_eq!(imported.summary.imported, 0);
            assert!(repository.get_activities().unwrap().is_empty());
            // Exercise ImportApply itself too: it must not use the cash-row exception.
            let prepared = service
                .prepare_activities_for_import(vec![NewActivity::from(row)], &account)
                .await
                .unwrap();
            assert!(prepared.prepared.is_empty());
            assert_eq!(prepared.errors.len(), 1, "{subtype}");
        }
    }

    #[tokio::test]
    async fn test_import_rejects_drip_without_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let drip = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: String::new(),
            activity_type: "DIVIDEND".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("DRIP".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![drip])
            .await
            .expect("import should complete with validation feedback");

        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.skipped, 1);
        let errors = result.activities[0]
            .errors
            .as_ref()
            .expect("expected import errors");
        assert!(errors.contains_key("symbol"));
    }

    #[tokio::test]
    async fn test_import_rejects_dividend_in_kind_without_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let dividend_in_kind = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: String::new(),
            activity_type: "DIVIDEND".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("DIVIDEND_IN_KIND".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![dividend_in_kind])
            .await
            .expect("import should complete with validation feedback");

        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.skipped, 1);
        let errors = result.activities[0]
            .errors
            .as_ref()
            .expect("expected import errors");
        assert!(errors.contains_key("symbol"));
    }

    #[tokio::test]
    async fn test_import_rejects_staking_reward_without_resolution_metadata() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let staking_reward = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "ETH".to_string(),
            activity_type: "INTEREST".to_string(),
            quantity: Some(dec!(0.25)),
            unit_price: Some(dec!(4000)),
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(1000)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Ethereum".to_string()),
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("STAKING_REWARD".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![staking_reward])
            .await
            .expect("import should complete with validation feedback");

        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.skipped, 1);
        let errors = result.activities[0]
            .errors
            .as_ref()
            .expect("expected import errors");
        assert!(errors.contains_key("quoteCcy"));
        assert!(errors.contains_key("instrumentType"));
    }

    #[tokio::test]
    async fn test_import_keeps_mismatched_known_subtype_as_metadata() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let mismatched_subtype = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "AAPL".to_string(),
            activity_type: "DIVIDEND".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Apple".to_string()),
            exchange_mic: Some("XNAS".to_string()),
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("STAKING_REWARD".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![mismatched_subtype])
            .await
            .expect("import should keep subtype labels as metadata");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(
            result.activities[0].subtype.as_deref(),
            Some("STAKING_REWARD")
        );
    }

    #[tokio::test]
    async fn test_import_allows_unknown_provider_subtype_label() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let option_buy = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "AAPL251219C00200000".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(5)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("AAPL Dec 2025 200 Call".to_string()),
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("OPTION".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("BUY_TO_OPEN".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![option_buy])
            .await
            .expect("import should canonicalize provider position subtype labels");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(
            result.activities[0].subtype.as_deref(),
            Some("POSITION_OPEN")
        );
    }

    #[tokio::test]
    async fn test_check_import_accepts_cash_dividend_without_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let cash_dividend = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: String::new(),
            activity_type: "DIVIDEND".to_string(),
            quantity: None,
            unit_price: None,
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(42)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![cash_dividend])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        assert!(result[0].is_valid);
        assert!(result[0]
            .errors
            .as_ref()
            .is_none_or(|errors| errors.is_empty()));
        assert_eq!(result[0].symbol, "");
        assert_eq!(result[0].asset_id, None);
    }

    #[tokio::test]
    async fn test_import_accepts_cash_dividend_without_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let cash_dividend = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: String::new(),
            activity_type: "DIVIDEND".to_string(),
            quantity: None,
            unit_price: None,
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(42)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![cash_dividend])
            .await
            .expect("cash dividend import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.skipped, 0);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].activity_type, "DIVIDEND");
        assert_eq!(stored[0].asset_id, None);
    }

    #[tokio::test]
    async fn test_import_accepts_resolved_symbol_rows_without_rechecking() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);
        asset_service.add_asset(create_test_asset_with_instrument(
            "vwrpl-uuid",
            "VWRPL",
            Some("XLON"),
            Some(InstrumentType::Equity),
            "GBP",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let resolved = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRPL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World UCITS ETF".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![resolved])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.skipped, 0);
        assert_eq!(result.activities.len(), 1);
        assert!(result.activities[0].is_valid);
    }

    #[tokio::test]
    async fn test_import_accepts_manual_equity_without_exchange_mic() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);
        asset_service.add_asset(create_test_asset_with_instrument(
            "vwrpl-uuid",
            "VWRPL",
            Some("XLON"),
            Some(InstrumentType::Equity),
            "GBP",
        ));

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service.clone(),
            fx_service,
            quote_service,
        );

        let manual_row = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRPL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World UCITS ETF".to_string()),
            exchange_mic: None,
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MANUAL".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![manual_row])
            .await
            .expect("manual quote import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.skipped, 0);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 1);
        // The writer boundary now ensures the asset during import (a manual
        // asset is created from the row's own facts); what still must NOT
        // happen is a live provider MIC resolution during persistence -
        // ImportApply mode forbids live resolution, so the created asset
        // carries no exchange MIC.
        let asset_id = stored[0]
            .asset_id
            .as_deref()
            .expect("symbol-only import rows resolve their asset before persistence");
        let created = asset_service
            .get_asset_by_id(asset_id)
            .expect("created asset should be readable");
        assert!(created.instrument_exchange_mic.is_none());
    }

    #[tokio::test]
    async fn test_import_rejects_dates_before_supported_history() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let invalid_date_row = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "1969-12-31".to_string(),
            symbol: "VWRPL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(132)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(132)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World UCITS ETF".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![invalid_date_row])
            .await
            .expect("import should return validation feedback");

        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.skipped, 1);

        let errors = result.activities[0]
            .errors
            .as_ref()
            .expect("expected prepare errors");
        assert!(errors.contains_key("activityDate"));
        assert!(!errors.contains_key("symbol"));
        assert!(errors["activityDate"]
            .iter()
            .any(|message| message.contains("on or after 1970-01-01")));
    }

    #[tokio::test]
    async fn test_import_keeps_cash_rows_without_symbol_resolution() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let cash_row = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: String::new(),
            activity_type: "DEPOSIT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: Some("Cash top up".to_string()),
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![cash_row])
            .await
            .expect("cash import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.skipped, 0);
        assert_eq!(result.activities[0].symbol, "");
        assert!(result.activities[0].exchange_mic.is_none());
        assert!(result.activities[0].quote_ccy.is_none());
        assert!(result.activities[0].instrument_type.is_none());
    }

    #[tokio::test]
    async fn test_import_stamps_inserted_activities_with_import_run_id() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let import_run_repository = Arc::new(MockImportRunRepository::default());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::with_import_run_repository(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
            import_run_repository.clone(),
        );

        let activity = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-01-07".to_string(),
            symbol: String::new(),
            activity_type: "DEPOSIT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![activity])
            .await
            .expect("cash import should succeed");

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0].import_run_id.as_deref(),
            Some(result.import_run_id.as_str())
        );

        let import_run = import_run_repository
            .get_by_id(&result.import_run_id)
            .expect("import run lookup should succeed")
            .expect("import run should be stored");
        assert_eq!(import_run.status, ImportRunStatus::Applied);
        // Its rows are keyed by their description: never taken for imports
        // keyed by their notes, on this device or any other.
        assert!(import_run.summary.expect("run summary").description_keys);
        let run_json =
            serde_json::to_value(&import_run_repository.runs.lock().unwrap()[0]).expect("run JSON");
        assert_eq!(
            run_json["summary"]["descriptionKeys"],
            serde_json::json!(true)
        );
    }

    #[tokio::test]
    async fn test_import_links_transfer_pairs_using_offset_local_date_and_clears_external_metadata()
    {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);
        let destination_account = create_test_account("acc-2", "USD");
        account_service.add_account(destination_account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let transfer_out = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_OUT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: Some("Internal transfer out".to_string()),
            account_id: Some("acc-2".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let transfer_in = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31T23:30:00-05:00".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_IN".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: Some("Internal transfer in".to_string()),
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(2),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![transfer_out, transfer_in])
            .await
            .expect("transfer import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 2);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2);

        let transfer_out_stored = stored
            .iter()
            .find(|activity| activity.activity_type == "TRANSFER_OUT")
            .expect("TRANSFER_OUT should exist");
        let transfer_in_stored = stored
            .iter()
            .find(|activity| activity.activity_type == "TRANSFER_IN")
            .expect("TRANSFER_IN should exist");

        assert!(
            transfer_out_stored.source_group_id.is_some(),
            "transfer out should be linked"
        );
        assert_eq!(
            transfer_out_stored.source_group_id, transfer_in_stored.source_group_id,
            "paired transfers should share the same source_group_id"
        );
        assert_eq!(
            transfer_out_stored
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("flow"))
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool()),
            Some(false),
            "auto-linked transfer out should be marked internal"
        );
        assert_eq!(
            transfer_in_stored
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("flow"))
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool()),
            Some(false),
            "auto-linked transfer in should be marked internal"
        );
    }

    #[tokio::test]
    async fn test_import_does_not_auto_link_same_account_same_currency_transfer_pairs() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let transfer_out = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_OUT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let transfer_in = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_IN".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(2),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![transfer_out, transfer_in])
            .await
            .expect("transfer import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 2);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2);

        for activity in stored {
            assert!(
                activity.source_group_id.is_none(),
                "same-account transfer leg should not be auto-linked"
            );
            assert_eq!(
                activity
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.get("flow"))
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool()),
                Some(true),
                "unlinked same-account leg should keep its external flag"
            );
        }
    }

    #[tokio::test]
    async fn test_import_auto_links_same_account_cash_fx_transfer_pairs() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let transfer_in = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-01-07".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_IN".to_string(),
            quantity: None,
            unit_price: None,
            currency: "CAD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(32.93)),
            comment: Some("FxExchange".to_string()),
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: Some("FXEXCHANGE".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(false),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let transfer_out = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-01-07".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_OUT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(24.33)),
            comment: Some("FxExchange".to_string()),
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(2),
            fx_rate: None,
            subtype: Some("FXEXCHANGE".to_string()),
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(false),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![transfer_in, transfer_out])
            .await
            .expect("same-account FX import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 2);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2);

        let transfer_out_stored = stored
            .iter()
            .find(|activity| activity.activity_type == "TRANSFER_OUT")
            .expect("TRANSFER_OUT should exist");
        let transfer_in_stored = stored
            .iter()
            .find(|activity| activity.activity_type == "TRANSFER_IN")
            .expect("TRANSFER_IN should exist");

        assert!(transfer_out_stored.source_group_id.is_some());
        assert_eq!(
            transfer_out_stored.source_group_id,
            transfer_in_stored.source_group_id
        );
        assert!(transfer_in_stored.fx_rate.is_none());
        assert!(transfer_out_stored.fx_rate.is_none());

        for activity in [transfer_in_stored, transfer_out_stored] {
            let metadata = activity
                .metadata
                .as_ref()
                .expect("linked FX transfer should have metadata");
            assert_eq!(
                metadata
                    .get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool()),
                Some(false)
            );
            let fx = metadata.get("fx").expect("FX metadata should be present");
            assert_eq!(
                fx.get("sourceCurrency").and_then(|v| v.as_str()),
                Some("USD")
            );
            assert_eq!(
                fx.get("destinationCurrency").and_then(|v| v.as_str()),
                Some("CAD")
            );
            assert_eq!(
                fx.get("sourceAmount").and_then(|v| v.as_str()),
                Some("24.33")
            );
            assert_eq!(
                fx.get("destinationAmount").and_then(|v| v.as_str()),
                Some("32.93")
            );
            assert_eq!(
                fx.get("rateSource").and_then(|v| v.as_str()),
                Some("implied_from_import")
            );
            assert!(fx.get("impliedRate").and_then(|v| v.as_str()).is_some());
        }
    }

    #[tokio::test]
    async fn test_import_does_not_auto_link_same_account_cash_fx_without_fx_provenance() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "CAD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let cash_transfer = |activity_type: &str, currency: &str, amount: Decimal| ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-01-07".to_string(),
            symbol: String::new(),
            activity_type: activity_type.to_string(),
            quantity: None,
            unit_price: None,
            currency: currency.to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(amount),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: None,
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(false),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![
                cash_transfer("TRANSFER_IN", "CAD", dec!(32.93)),
                cash_transfer("TRANSFER_OUT", "USD", dec!(24.33)),
            ])
            .await
            .expect("same-account cash transfer import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 2);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2);
        for activity in stored {
            assert!(
                activity.source_group_id.is_none(),
                "same-account different-currency cash transfers without FX provenance should not be auto-linked"
            );
            assert!(
                activity.metadata.is_none(),
                "unlinked internal rows should not gain generated FX metadata"
            );
        }
    }

    #[tokio::test]
    async fn test_import_does_not_auto_link_transfer_when_matching_leg_is_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let date = DateTime::parse_from_rfc3339("2025-12-31T00:00:00Z")
            .expect("valid date")
            .with_timezone(&Utc);
        let existing_transfer_in_key = crate::activities::compute_idempotency_key(
            "acc-1",
            "TRANSFER_IN",
            &date,
            None,
            None,
            None,
            Some(dec!(500)),
            None,
            "USD",
            None,
            None,
        );
        activity_repository
            .activities
            .lock()
            .unwrap()
            .push(Activity {
                description: None,
                id: "existing-transfer-in".to_string(),
                account_id: "acc-1".to_string(),
                asset_id: None,
                activity_type: "TRANSFER_IN".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(500)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": true } })),
                source_system: Some("CSV".to_string()),
                source_record_id: None,
                source_group_id: None,
                idempotency_key: Some(existing_transfer_in_key),
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            });

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let transfer_out = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_OUT".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let transfer_in_duplicate = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2025-12-31".to_string(),
            symbol: String::new(),
            activity_type: "TRANSFER_IN".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(2),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![transfer_out, transfer_in_duplicate])
            .await
            .expect("transfer import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 1);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        let imported_transfer_out = stored
            .iter()
            .find(|activity| activity.activity_type == "TRANSFER_OUT")
            .expect("TRANSFER_OUT should be inserted");

        assert!(
            imported_transfer_out.source_group_id.is_none(),
            "single inserted leg should not get an orphan source_group_id"
        );
        assert_eq!(
            imported_transfer_out
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("flow"))
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool()),
            Some(true),
            "unpaired inserted leg should keep its external flag"
        );
    }

    #[test]
    fn find_transfer_match_candidates_returns_cash_matches_only() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        activity_repository.add_activity(create_cash_transfer_activity(
            "source-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-01-15T00:00:00Z",
            dec!(100),
            "USD",
        ));
        activity_repository.add_activity(create_cash_transfer_activity(
            "cash-match",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-17T00:00:00Z",
            dec!(100),
            "USD",
        ));
        activity_repository.add_activity(create_cash_transfer_activity(
            "wrong-amount",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-17T00:00:00Z",
            dec!(101),
            "USD",
        ));
        activity_repository.add_activity(create_cash_transfer_activity(
            "same-account",
            "acc-a",
            "TRANSFER_IN",
            "2024-01-17T00:00:00Z",
            dec!(100),
            "USD",
        ));
        activity_repository.add_activity(create_cash_transfer_activity(
            "same-account-fx",
            "acc-a",
            "TRANSFER_IN",
            "2024-01-17T00:00:00Z",
            dec!(135),
            "CAD",
        ));
        let mut linked = create_cash_transfer_activity(
            "already-linked",
            "acc-c",
            "TRANSFER_IN",
            "2024-01-17T00:00:00Z",
            dec!(100),
            "USD",
        );
        linked.source_group_id = Some("group-1".to_string());
        activity_repository.add_activity(linked);
        let mut linked_counterpart = create_cash_transfer_activity(
            "already-linked-out",
            "acc-d",
            "TRANSFER_OUT",
            "2024-01-17T00:00:00Z",
            dec!(100),
            "USD",
        );
        linked_counterpart.source_group_id = Some("group-1".to_string());
        activity_repository.add_activity(linked_counterpart);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let candidates = activity_service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "source-out".to_string(),
                window_days: Some(7),
                limit: Some(25),
                include_cash_flows: false,
            })
            .expect("candidate search should succeed");

        assert_eq!(
            candidates
                .iter()
                .map(|candidate| candidate.activity.id.as_str())
                .collect::<Vec<_>>(),
            vec!["cash-match", "same-account-fx"]
        );
        let cash_match = candidates
            .iter()
            .find(|candidate| candidate.activity.id == "cash-match")
            .expect("cross-account cash candidate");
        assert_eq!(cash_match.match_kind, "cash");
        assert!(cash_match
            .warnings
            .iter()
            .any(|warning| warning.contains("Dates differ")));

        let fx_match = candidates
            .iter()
            .find(|candidate| candidate.activity.id == "same-account-fx")
            .expect("same-account FX candidate");
        assert_eq!(fx_match.match_kind, "cash_fx_conversion");
        assert!(fx_match
            .reasons
            .iter()
            .any(|reason| reason == "Cash FX conversion"));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.activity.id == "same-account"));
    }

    #[test]
    fn find_transfer_match_candidates_allows_orphan_source_group() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut source = create_cash_transfer_activity(
            "source-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-01-15T00:00:00Z",
            dec!(100),
            "USD",
        );
        source.source_group_id = Some("orphan-group".to_string());
        activity_repository.add_activity(source);
        activity_repository.add_activity(create_cash_transfer_activity(
            "cash-match",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-15T00:00:00Z",
            dec!(100),
            "USD",
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let candidates = activity_service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "source-out".to_string(),
                window_days: Some(7),
                limit: Some(25),
                include_cash_flows: false,
            })
            .expect("candidate search should succeed");

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].activity.id, "cash-match");
    }

    /// Unlinked transfers for the scan, one per link state: two that match
    /// each other and an orphan from a broken pair (all three reported by the
    /// Health Center), plus an old one and one with no match, both marked
    /// external, as imports mark them. Left out: a linked pair without the
    /// internal marker, a pair linked across to an archived account, a draft,
    /// and a transfer in the archived account (`acc-closed` is not among the
    /// open accounts).
    fn unlinked_transfer_service() -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-a", "USD"));
        account_service.add_account(create_test_account("acc-b", "USD"));
        let activity_repository = Arc::new(MockActivityRepository::new());
        // The fixture marks transfers external; these three are not.
        let internal = |id, account_id, activity_type, date, amount, group: Option<&str>| {
            let mut transfer =
                create_cash_transfer_activity(id, account_id, activity_type, date, amount, "USD");
            transfer.metadata = None;
            transfer.source_group_id = group.map(str::to_string);
            transfer
        };
        for transfer in [
            internal(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-01-15T00:00:00Z",
                dec!(100),
                None,
            ),
            internal(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-01-15T00:00:00Z",
                dec!(100),
                None,
            ),
            internal(
                "orphan-out",
                "acc-a",
                "TRANSFER_OUT",
                "2024-02-01T00:00:00Z",
                dec!(70),
                Some("orphan-group"),
            ),
            create_cash_transfer_activity(
                "in-old",
                "acc-b",
                "TRANSFER_IN",
                "2023-06-01T00:00:00Z",
                dec!(50),
                "USD",
            ),
            create_cash_transfer_activity(
                "outside-in",
                "acc-b",
                "TRANSFER_IN",
                "2024-01-12T00:00:00Z",
                dec!(45),
                "USD",
            ),
            create_cash_transfer_activity(
                "closed-out",
                "acc-closed",
                "TRANSFER_OUT",
                "2024-01-10T00:00:00Z",
                dec!(40),
                "USD",
            ),
            internal(
                "paired-out",
                "acc-a",
                "TRANSFER_OUT",
                "2024-01-20T00:00:00Z",
                dec!(30),
                Some("pair-group"),
            ),
            internal(
                "paired-in",
                "acc-b",
                "TRANSFER_IN",
                "2024-01-20T00:00:00Z",
                dec!(30),
                Some("pair-group"),
            ),
        ] {
            activity_repository.add_activity(transfer);
        }
        // Linked across to an account that is now archived.
        activity_repository.add_activity(internal(
            "kept-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-01-25T00:00:00Z",
            dec!(20),
            Some("cross-group"),
        ));
        activity_repository.add_activity(internal(
            "archived-in",
            "acc-closed",
            "TRANSFER_IN",
            "2024-01-25T00:00:00Z",
            dec!(20),
            Some("cross-group"),
        ));
        let mut draft = internal(
            "draft-in",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-16T00:00:00Z",
            dec!(100),
            None,
        );
        draft.status = ActivityStatus::Draft;
        activity_repository.add_activity(draft);

        ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    fn unlinked_ids(unlinked: &UnlinkedTransfers) -> Vec<&str> {
        unlinked
            .transfers
            .iter()
            .map(|transfer| transfer.activity.id.as_str())
            .collect()
    }

    #[tokio::test]
    async fn find_unlinked_transfers_lists_unlinked_transfers_with_state_and_candidates() {
        let service = unlinked_transfer_service();
        let unlinked = service
            .find_unlinked_transfers(UnlinkedTransfersRequest::default())
            .await
            .expect("scan");

        assert_eq!(unlinked.total, 5);
        assert_eq!(
            unlinked_ids(&unlinked),
            vec!["orphan-out", "in-1", "out-1", "outside-in", "in-old"]
        );
        assert_eq!(
            unlinked
                .transfers
                .iter()
                .map(|transfer| transfer.link_state)
                .collect::<Vec<_>>(),
            vec![
                TransferLinkState::BrokenLink,
                TransferLinkState::NeedsCounterpart,
                TransferLinkState::NeedsCounterpart,
                TransferLinkState::External,
                TransferLinkState::External,
            ]
        );
        for transfer in &unlinked.transfers {
            // The same candidates the Link Transfer dialog shows.
            let dialog = service
                .find_transfer_match_candidates(TransferMatchCandidateRequest {
                    activity_id: transfer.activity.id.clone(),
                    window_days: Some(7),
                    limit: Some(3),
                    include_cash_flows: false,
                })
                .expect("candidates");
            let ids = |candidates: &[TransferMatchCandidate]| {
                candidates
                    .iter()
                    .map(|candidate| candidate.activity.id.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                ids(&transfer.candidates),
                ids(&dialog),
                "{}",
                transfer.activity.id
            );
        }
        let out = &unlinked.transfers[2];
        assert_eq!(out.candidates.len(), 1);
        assert_eq!(out.candidates[0].activity.id, "in-1");
        assert!(unlinked.transfers[4].candidates.is_empty());
    }

    #[tokio::test]
    async fn find_unlinked_transfers_applies_scope_filters_and_paging() {
        let service = unlinked_transfer_service();
        let scan = |request: UnlinkedTransfersRequest| {
            let service = &service;
            async move {
                service
                    .find_unlinked_transfers(request)
                    .await
                    .expect("scan")
            }
        };

        let by_account = scan(UnlinkedTransfersRequest {
            account_id: Some("acc-a".to_string()),
            ..Default::default()
        })
        .await;
        assert_eq!(unlinked_ids(&by_account), vec!["orphan-out", "out-1"]);

        let by_dates = scan(UnlinkedTransfersRequest {
            start_date: NaiveDate::from_ymd_opt(2024, 1, 1),
            end_date: NaiveDate::from_ymd_opt(2024, 1, 31),
            ..Default::default()
        })
        .await;
        assert_eq!(unlinked_ids(&by_dates), vec!["in-1", "out-1", "outside-in"]);

        let health_reported = scan(UnlinkedTransfersRequest {
            link_states: Some(vec![
                TransferLinkState::NeedsCounterpart,
                TransferLinkState::BrokenLink,
            ]),
            ..Default::default()
        })
        .await;
        assert_eq!(
            unlinked_ids(&health_reported),
            vec!["orphan-out", "in-1", "out-1"]
        );

        let page = scan(UnlinkedTransfersRequest {
            offset: Some(1),
            limit: Some(2),
            ..Default::default()
        })
        .await;
        assert_eq!(unlinked_ids(&page), vec!["in-1", "out-1"]);
        assert_eq!(page.total, 5);

        let one = scan(UnlinkedTransfersRequest {
            activity_id: Some("out-1".to_string()),
            ..Default::default()
        })
        .await;
        assert_eq!(unlinked_ids(&one), vec!["out-1"]);
        assert!(one.linked.is_none());
    }

    /// A lookup of a linked transfer names its other side from the same pairs
    /// the scan resolves: a pair without the internal marker, and a pair whose
    /// other side is in an archived account.
    #[tokio::test]
    async fn find_unlinked_transfers_names_the_other_side_of_a_linked_transfer() {
        let service = unlinked_transfer_service();
        for (id, counterpart) in [("paired-out", "paired-in"), ("kept-out", "archived-in")] {
            let lookup = service
                .find_unlinked_transfers(UnlinkedTransfersRequest {
                    activity_id: Some(id.to_string()),
                    ..Default::default()
                })
                .await
                .expect("lookup");
            assert_eq!(lookup.total, 0, "{id}");
            let linked = lookup.linked.expect("linked");
            assert_eq!(linked.counterpart_id, counterpart);
            assert_eq!(linked.link_state, TransferLinkState::Linked);
        }
    }

    /// A posted cash leg with no external marker, as broker syncs leave them.
    fn review_leg(
        id: &str,
        account_id: &str,
        activity_type: &str,
        date: &str,
        amount: Decimal,
    ) -> Activity {
        let mut leg =
            create_cash_transfer_activity(id, account_id, activity_type, date, amount, "USD");
        leg.metadata = None;
        leg
    }

    fn review_service(
        activities: Vec<Activity>,
    ) -> (
        ActivityService,
        Arc<MockActivityRepository>,
        Arc<MockDomainEventSink>,
    ) {
        let account_service = Arc::new(MockAccountService::new());
        for id in ["acc-a", "acc-b", "acc-c"] {
            account_service.add_account(create_test_account(id, "USD"));
        }
        let activity_repository = Arc::new(MockActivityRepository::new());
        for activity in activities {
            activity_repository.add_activity(activity);
        }
        let event_sink = Arc::new(MockDomainEventSink::new());
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
        .with_event_sink(event_sink.clone());
        (service, activity_repository, event_sink)
    }

    /// Each certain pair's two ids, sorted, in review order.
    fn certain_pairs(review: &TransferMatchReview) -> Vec<[String; 2]> {
        review
            .certain
            .iter()
            .map(|row| {
                assert_eq!(row.candidates.len(), 1, "{}", row.activity.id);
                assert_eq!(row.candidates[0].confidence, "high");
                let mut pair = [
                    row.activity.id.clone(),
                    row.candidates[0].activity.id.clone(),
                ];
                pair.sort();
                pair
            })
            .collect()
    }

    /// Each row needing a look, with its candidates' ids.
    fn review_rows(review: &TransferMatchReview) -> Vec<(&str, Vec<&str>)> {
        review
            .needs_review
            .iter()
            .map(|row| {
                (
                    row.activity.id.as_str(),
                    row.candidates
                        .iter()
                        .map(|candidate| candidate.activity.id.as_str())
                        .collect(),
                )
            })
            .collect()
    }

    fn pair(left: &str, right: &str) -> [String; 2] {
        let mut pair = [left.to_string(), right.to_string()];
        pair.sort();
        pair
    }

    /// A sync can save a card payment's card side as a refund or credit. The
    /// review suggests it when the same amount left a non-card account, but
    /// never as certain: a real refund can match a withdrawal by chance.
    #[tokio::test]
    async fn review_suggests_a_card_credit_matching_a_bank_withdrawal() {
        let mut second_card = create_test_account("card-2", "USD");
        second_card.account_type = crate::accounts::account_types::CREDIT_CARD.to_string();
        let mut inactive_card = create_test_account("card-3", "USD");
        inactive_card.account_type = crate::accounts::account_types::CREDIT_CARD.to_string();
        inactive_card.is_active = false;
        let mut card = create_test_account("card", "USD");
        card.account_type = crate::accounts::account_types::CREDIT_CARD.to_string();
        let (service, _) = convert_test_service_with_accounts(
            vec![
                review_leg(
                    "card-credit",
                    "card",
                    "CREDIT",
                    "2024-03-01T12:00:00Z",
                    dec!(450),
                ),
                review_leg(
                    "bank-out",
                    "bank",
                    "WITHDRAWAL",
                    "2024-03-02T12:00:00Z",
                    dec!(450),
                ),
                // Another card's charge is spending, not the payment's other side.
                review_leg(
                    "card-2-charge",
                    "card-2",
                    "WITHDRAWAL",
                    "2024-03-01T12:00:00Z",
                    dec!(450),
                ),
                // So is an inactive card's.
                review_leg(
                    "card-3-charge",
                    "card-3",
                    "WITHDRAWAL",
                    "2024-03-01T12:00:00Z",
                    dec!(450),
                ),
                // A refund with nothing matching stays a refund.
                review_leg(
                    "lone-refund",
                    "card",
                    "CREDIT",
                    "2024-03-05T12:00:00Z",
                    dec!(80),
                ),
                // A bank's credit is income or a refund, never a card payment.
                review_leg(
                    "bank-credit",
                    "bank",
                    "CREDIT",
                    "2024-03-01T12:00:00Z",
                    dec!(450),
                ),
            ],
            vec![
                card,
                second_card,
                inactive_card,
                create_test_account("bank", "USD"),
            ],
        );

        let review = service.review_transfer_matches().await.expect("review");

        assert!(review.certain.is_empty());
        assert_eq!(
            review_rows(&review),
            vec![("card-credit", vec!["bank-out"])]
        );
    }

    /// Legs that certain pairs take are dropped before the review keeps a
    /// row's candidates, so a match behind many of them still shows.
    #[tokio::test]
    async fn review_keeps_a_match_behind_many_certain_pairs() {
        let mut legs = Vec::new();
        for k in 0..25 {
            let date = format!("2024-03-01T15:00:00.{:03}Z", k + 1);
            legs.push(review_leg(
                &format!("pair-out-{k}"),
                "acc-a",
                "TRANSFER_OUT",
                &date,
                dec!(500),
            ));
            legs.push(review_leg(
                &format!("pair-in-{k}"),
                "acc-b",
                "TRANSFER_IN",
                &date,
                dec!(500),
            ));
        }
        legs.push(review_leg(
            "lone-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-03-01T08:00:00Z",
            dec!(500),
        ));
        legs.push(review_leg(
            "lone-in",
            "acc-c",
            "TRANSFER_IN",
            "2024-03-02T10:00:00Z",
            dec!(500),
        ));
        let (service, _, _) = review_service(legs);

        let review = service.review_transfer_matches().await.expect("review");

        assert_eq!(review.certain.len(), 25);
        let rows: Vec<(&str, Vec<&str>)> = review
            .needs_review
            .iter()
            .map(|row| {
                (
                    row.activity.id.as_str(),
                    row.candidates
                        .iter()
                        .map(|candidate| candidate.activity.id.as_str())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(rows, vec![("lone-in", vec!["lone-out"])]);
    }

    /// The review reads each transfer's 7-day window by calendar day: a leg
    /// late on the seventh day is a candidate, one early on the eighth is not.
    #[tokio::test]
    async fn review_candidates_cover_seven_calendar_days_either_side() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-10T12:00:00Z",
                dec!(500),
            ),
            review_leg(
                "in-day-7",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-17T23:59:59Z",
                dec!(500),
            ),
            review_leg(
                "in-day-8",
                "acc-c",
                "TRANSFER_IN",
                "2024-03-02T00:00:00Z",
                dec!(500),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert!(review.certain.is_empty());
        let rows: Vec<(&str, Vec<&str>)> = review
            .needs_review
            .iter()
            .map(|row| {
                (
                    row.activity.id.as_str(),
                    row.candidates
                        .iter()
                        .map(|candidate| candidate.activity.id.as_str())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![("in-day-7", vec!["out"]), ("in-day-8", Vec::new())]
        );
    }

    /// Wealthsimple books both legs of an internal transfer at the same
    /// millisecond, which tells two identical same-day transfers apart.
    #[tokio::test]
    async fn review_pairs_identical_same_day_transfers_by_sub_second_time() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T14:05:09.123Z",
                dec!(500),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-01T14:05:09.123Z",
                dec!(500),
            ),
            review_leg(
                "out-2",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T16:30:00.456Z",
                dec!(500),
            ),
            review_leg(
                "in-2",
                "acc-c",
                "TRANSFER_IN",
                "2024-03-01T16:30:00.456Z",
                dec!(500),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert_eq!(
            certain_pairs(&review),
            vec![pair("in-2", "out-2"), pair("in-1", "out-1")]
        );
        assert!(review.needs_review.is_empty());
        let candidate = &review.certain[0].candidates[0];
        assert!(candidate
            .reason_codes
            .contains(&TransferMatchReason::SameTime));
        assert!(candidate.reasons.contains(&"Same time".to_string()));
        assert!(candidate.warning_codes.is_empty());
    }

    /// Whole-second times may be dates entered without a time, so identical
    /// ones are no evidence: two identical same-day transfers stay ambiguous.
    #[tokio::test]
    async fn review_keeps_identical_transfers_without_sub_second_time_for_a_look() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "out-2",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "in-2",
                "acc-c",
                "TRANSFER_IN",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert!(review.certain.is_empty());
        // in-1 and out-1 are each other's best candidate and share a row.
        assert_eq!(
            review_rows(&review),
            vec![
                ("in-1", vec!["out-1", "out-2"]),
                ("in-2", vec!["out-1", "out-2"]),
                ("out-2", vec!["in-1", "in-2"]),
            ]
        );
        for candidate in review.needs_review.iter().flat_map(|row| &row.candidates) {
            assert_eq!(candidate.confidence, "medium");
            assert_eq!(
                candidate.warning_codes,
                vec![TransferMatchWarning::AnotherMatch]
            );
        }
    }

    /// A same-day match is certain only when it is one-to-one in both
    /// directions; the Link Transfer dialog's candidates carry the same rating.
    #[tokio::test]
    async fn review_links_same_day_matches_only_when_one_to_one_both_ways() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            // out-2 has two same-day matches; each of them has only out-2.
            review_leg(
                "out-2",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-05T00:00:00Z",
                dec!(700),
            ),
            review_leg(
                "in-2",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-05T00:00:00Z",
                dec!(700),
            ),
            review_leg(
                "in-3",
                "acc-c",
                "TRANSFER_IN",
                "2024-03-05T00:00:00Z",
                dec!(700),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert_eq!(certain_pairs(&review), vec![pair("in-1", "out-1")]);
        assert_eq!(
            review_rows(&review),
            vec![("in-2", vec!["out-2"]), ("in-3", vec!["out-2"]),]
        );
        assert!(review
            .needs_review
            .iter()
            .flat_map(|row| &row.candidates)
            .all(|candidate| candidate.confidence == "medium"
                && candidate
                    .warning_codes
                    .contains(&TransferMatchWarning::AnotherMatch)));

        let dialog = |activity_id: &str| {
            service
                .find_transfer_match_candidates(TransferMatchCandidateRequest {
                    activity_id: activity_id.to_string(),
                    window_days: Some(7),
                    limit: Some(25),
                    include_cash_flows: false,
                })
                .expect("candidates")
                .into_iter()
                .map(|candidate| (candidate.activity.id, candidate.confidence))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            dialog("out-1"),
            vec![("in-1".to_string(), "high".to_string())]
        );
        assert_eq!(
            dialog("in-2"),
            vec![("out-2".to_string(), "medium".to_string())]
        );
    }

    /// An exact sub-second match is certain even when another transfer
    /// matches on the day; that other one keeps its row, without the legs of
    /// the certain pair as candidates.
    #[tokio::test]
    async fn review_prefers_a_sub_second_match_over_a_same_day_rival() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T10:00:00.250Z",
                dec!(500),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-01T10:00:00.250Z",
                dec!(500),
            ),
            review_leg(
                "in-2",
                "acc-c",
                "TRANSFER_IN",
                "2024-03-01T18:00:00Z",
                dec!(500),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert_eq!(certain_pairs(&review), vec![pair("in-1", "out-1")]);
        assert_eq!(review_rows(&review), vec![("in-2", vec![])]);
    }

    /// Converting a deposit or withdrawal needs a look, and a leg marked
    /// external may be the user's call, so neither is ever certain. A
    /// deposit and a withdrawal with no transfer leg are not reviewed.
    #[tokio::test]
    async fn review_never_links_look_alikes_or_external_legs_together() {
        let mut deposit = review_leg(
            "dep-1",
            "acc-b",
            "DEPOSIT",
            "2024-04-01T00:00:00Z",
            dec!(300),
        );
        deposit.source_system = Some("CSV".to_string());
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-04-01T00:00:00Z",
                dec!(300),
            ),
            deposit,
            review_leg(
                "out-2",
                "acc-a",
                "TRANSFER_OUT",
                "2024-04-02T00:00:00Z",
                dec!(400),
            ),
            // The fixture marks the leg external.
            create_cash_transfer_activity(
                "in-ext",
                "acc-b",
                "TRANSFER_IN",
                "2024-04-02T00:00:00Z",
                dec!(400),
                "USD",
            ),
            review_leg(
                "wd-1",
                "acc-a",
                "WITHDRAWAL",
                "2024-04-03T00:00:00Z",
                dec!(900),
            ),
            review_leg(
                "dep-2",
                "acc-b",
                "DEPOSIT",
                "2024-04-03T00:00:00Z",
                dec!(900),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert!(review.certain.is_empty());
        assert_eq!(
            review_rows(&review),
            vec![("out-2", vec!["in-ext"]), ("out-1", vec!["dep-1"])]
        );
        for candidate in review.needs_review.iter().flat_map(|row| &row.candidates) {
            assert_eq!(candidate.confidence, "medium");
            assert!(candidate.warning_codes.is_empty());
        }
    }

    #[tokio::test]
    async fn review_shares_one_row_for_transfers_that_are_each_others_best_match() {
        let (service, _, _) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-05-01T00:00:00Z",
                dec!(250),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-05-03T00:00:00Z",
                dec!(250),
            ),
        ]);

        let review = service.review_transfer_matches().await.expect("review");

        assert!(review.certain.is_empty());
        assert_eq!(review_rows(&review), vec![("in-1", vec!["out-1"])]);
        assert_eq!(
            review.needs_review[0].candidates[0].warning_codes,
            vec![TransferMatchWarning::DatesDiffer { days: 2 }]
        );
    }

    #[tokio::test]
    async fn link_transfer_pairs_links_each_pair_and_emits_one_event() {
        let mut draft = review_leg(
            "in-3",
            "acc-b",
            "TRANSFER_IN",
            "2024-03-03T00:00:00Z",
            dec!(9),
        );
        draft.status = ActivityStatus::Draft;
        let (service, repository, event_sink) = review_service(vec![
            review_leg(
                "out-1",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "in-1",
                "acc-b",
                "TRANSFER_IN",
                "2024-03-01T00:00:00Z",
                dec!(500),
            ),
            review_leg(
                "out-2",
                "acc-a",
                "TRANSFER_OUT",
                "2024-02-01T00:00:00Z",
                dec!(70),
            ),
            review_leg(
                "in-2",
                "acc-c",
                "TRANSFER_IN",
                "2024-02-02T00:00:00Z",
                dec!(70),
            ),
            review_leg(
                "out-3",
                "acc-a",
                "TRANSFER_OUT",
                "2024-03-03T00:00:00Z",
                dec!(9),
            ),
            draft,
        ]);
        let request = |a: &str, b: &str| TransferPairLinkRequest {
            activity_a_id: a.to_string(),
            activity_b_id: b.to_string(),
        };

        let result = service
            .link_transfer_pairs(vec![
                request("out-1", "in-1"),
                request("out-3", "in-3"),
                request("in-2", " out-2 "),
                request("missing", "in-1"),
            ])
            .await
            .expect("batch");

        assert_eq!(
            result
                .linked
                .iter()
                .map(|pair| (pair.transfer_out_id.as_str(), pair.transfer_in_id.as_str()))
                .collect::<Vec<_>>(),
            vec![("out-1", "in-1"), ("out-2", "in-2")]
        );
        assert_eq!(
            result
                .errors
                .iter()
                .map(|error| error.index)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert!(result.errors[0].message.contains("not posted"));

        let stored = repository.get_activities().expect("activities");
        let resolution = TransferPairResolution::from_activities(&stored);
        for id in ["out-1", "in-1", "out-2", "in-2"] {
            let activity = stored.iter().find(|activity| activity.id == id).unwrap();
            assert_eq!(
                resolution.link_state(activity),
                Some(TransferLinkState::Linked),
                "{id}"
            );
        }
        for id in ["out-3", "in-3"] {
            assert!(resolution.pair_for_activity(id).is_none(), "{id}");
        }

        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DomainEvent::ActivitiesChanged {
                account_ids,
                currencies,
                earliest_activity_at_utc,
                ..
            } => {
                let mut account_ids = account_ids.clone();
                account_ids.sort();
                assert_eq!(account_ids, vec!["acc-a", "acc-b", "acc-c"]);
                assert_eq!(currencies, &vec!["USD".to_string()]);
                assert_eq!(
                    *earliest_activity_at_utc,
                    Some(parse_test_activity_datetime("2024-02-01T00:00:00Z"))
                );
            }
            event => panic!("expected ActivitiesChanged event, got {event:?}"),
        }
    }

    #[tokio::test]
    async fn link_transfer_pairs_rejects_oversized_batches_and_skips_the_event_without_links() {
        let (service, _, event_sink) = review_service(Vec::new());
        let request = |index: usize| TransferPairLinkRequest {
            activity_a_id: format!("out-{index}"),
            activity_b_id: format!("in-{index}"),
        };

        let oversized = service
            .link_transfer_pairs((0..501).map(request).collect())
            .await;
        assert!(oversized.is_err());

        let result = service
            .link_transfer_pairs(vec![request(0)])
            .await
            .expect("batch");
        assert!(result.linked.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(event_sink.events().is_empty());
    }

    #[test]
    fn find_transfer_match_candidates_matches_security_by_asset_and_quantity() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        activity_repository.add_activity(create_security_transfer_activity(
            "security-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-01-15T00:00:00Z",
            "SEC:AAPL:XNAS",
            dec!(10),
            dec!(150),
        ));
        activity_repository.add_activity(create_security_transfer_activity(
            "security-match",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-15T00:00:00Z",
            "SEC:AAPL:XNAS",
            dec!(10),
            dec!(153),
        ));
        activity_repository.add_activity(create_security_transfer_activity(
            "same-account-security",
            "acc-a",
            "TRANSFER_IN",
            "2024-01-15T00:00:00Z",
            "SEC:AAPL:XNAS",
            dec!(10),
            dec!(150),
        ));
        activity_repository.add_activity(create_security_transfer_activity(
            "wrong-quantity",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-15T00:00:00Z",
            "SEC:AAPL:XNAS",
            dec!(9),
            dec!(150),
        ));
        activity_repository.add_activity(create_security_transfer_activity(
            "wrong-asset",
            "acc-b",
            "TRANSFER_IN",
            "2024-01-15T00:00:00Z",
            "SEC:MSFT:XNAS",
            dec!(10),
            dec!(150),
        ));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let candidates = activity_service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "security-out".to_string(),
                window_days: Some(7),
                limit: Some(25),
                include_cash_flows: false,
            })
            .expect("candidate search should succeed");

        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].activity.id, "security-match");
        assert_eq!(candidates[0].match_kind, "security");
        assert!(candidates[0]
            .warnings
            .iter()
            .any(|warning| warning.contains("Prices differ")));
    }

    #[tokio::test]
    async fn unlink_transfer_activities_emits_activities_changed_event() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        )
        .with_event_sink(event_sink.clone());

        let earlier = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .expect("valid date")
            .with_timezone(&Utc);
        let later = DateTime::parse_from_rfc3339("2024-01-16T00:00:00Z")
            .expect("valid date")
            .with_timezone(&Utc);
        activity_repository.activities.lock().unwrap().extend([
            Activity {
                description: None,
                id: "transfer-in".to_string(),
                account_id: "acc-in".to_string(),
                asset_id: Some("asset-in".to_string()),
                activity_type: "TRANSFER_IN".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: later,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "CAD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: Some("MANUAL".to_string()),
                source_record_id: None,
                source_group_id: Some("transfer-group".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: earlier,
                updated_at: earlier,
            },
            Activity {
                description: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset_id: Some("asset-out".to_string()),
                activity_type: "TRANSFER_OUT".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: earlier,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: Some("MANUAL".to_string()),
                source_record_id: None,
                source_group_id: Some("transfer-group".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: earlier,
                updated_at: earlier,
            },
        ]);

        activity_service
            .unlink_transfer_activities("transfer-in".to_string(), "transfer-out".to_string())
            .await
            .expect("unlink should succeed");

        let stored = activity_repository
            .get_activities()
            .expect("stored activities");
        assert!(stored
            .iter()
            .all(|activity| activity.source_group_id.is_none()));
        assert!(stored.iter().all(|activity| {
            activity
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("flow"))
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool())
                == Some(true)
        }));

        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DomainEvent::ActivitiesChanged {
                account_ids,
                asset_ids,
                currencies,
                earliest_activity_at_utc,
            } => {
                let mut account_ids = account_ids.clone();
                account_ids.sort();
                assert_eq!(account_ids, vec!["acc-in", "acc-out"]);

                let mut asset_ids = asset_ids.clone();
                asset_ids.sort();
                assert_eq!(asset_ids, vec!["asset-in", "asset-out"]);

                let mut currencies = currencies.clone();
                currencies.sort();
                assert_eq!(currencies, vec!["CAD", "USD"]);
                assert_eq!(*earliest_activity_at_utc, Some(earlier));
            }
            event => panic!("expected ActivitiesChanged event, got {event:?}"),
        }
    }

    #[tokio::test]
    async fn save_internal_transfer_pair_creates_cross_currency_legs() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-twd", "TWD"));
        account_service.add_account(create_test_account("acc-usd", "USD"));

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: None,
                transfer_in_id: None,
                source_group_id: None,
                from_account_id: "acc-twd".to_string(),
                to_account_id: "acc-usd".to_string(),
                activity_date: "2026-06-03T20:20:00Z".to_string(),
                source_amount: Some(dec!(1000)),
                destination_amount: Some(dec!(31.20)),
                source_currency: "TWD".to_string(),
                destination_currency: "USD".to_string(),
                fx_rate: Some(dec!(0.0312)),
                notes: Some("Move cash".to_string()),
                transfer_mode: Some("cash".to_string()),
            })
            .await
            .expect("pair create should succeed");

        assert_eq!(result.transfer_out.account_id, "acc-twd");
        assert_eq!(result.transfer_out.currency, "TWD");
        assert_eq!(result.transfer_out.amount, Some(dec!(1000)));
        assert_eq!(result.transfer_in.account_id, "acc-usd");
        assert_eq!(result.transfer_in.currency, "USD");
        assert_eq!(result.transfer_in.amount, Some(dec!(31.20)));
        assert_eq!(result.transfer_in.fx_rate, None);
        assert_eq!(
            result.transfer_out.source_group_id,
            result.transfer_in.source_group_id
        );
        assert_eq!(
            result
                .transfer_out
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("flow"))
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool()),
            Some(false)
        );
    }

    fn convert_test_service(
        activities: Vec<Activity>,
        accounts: &[(&str, &str)],
    ) -> (ActivityService, Arc<MockActivityRepository>) {
        convert_test_service_with_accounts(
            activities,
            accounts
                .iter()
                .map(|(id, currency)| create_test_account(id, currency))
                .collect(),
        )
    }

    fn convert_test_service_with_accounts(
        activities: Vec<Activity>,
        accounts: Vec<Account>,
    ) -> (ActivityService, Arc<MockActivityRepository>) {
        let account_service = Arc::new(MockAccountService::new());
        for account in accounts {
            account_service.add_account(account);
        }
        let activity_repository = Arc::new(MockActivityRepository::new());
        for activity in activities {
            activity_repository.add_activity(activity);
        }
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, activity_repository)
    }

    #[tokio::test]
    async fn convert_to_internal_transfer_reports_a_racing_duplicate_leg() {
        let withdrawal = create_cash_transfer_activity(
            "withdrawal",
            "acc-join",
            ACTIVITY_TYPE_WITHDRAWAL,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        let (service, repository) = convert_test_service(
            vec![withdrawal],
            &[("acc-join", "CAD"), ("acc-cibc", "CAD")],
        );
        repository.fail_writes_with_idempotency_conflict();

        let err = service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "withdrawal".to_string(),
                counterpart_activity_id: None,
                counterpart_account_id: Some("acc-cibc".to_string()),
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .expect_err("a leg stored meanwhile is a duplicate");

        assert_eq!(err.public_error().error_code, "DUPLICATE_ACTIVITY");
    }

    #[tokio::test]
    async fn convert_to_internal_transfer_creates_the_other_leg() {
        let mut withdrawal = create_cash_transfer_activity(
            "withdrawal",
            "acc-join",
            ACTIVITY_TYPE_WITHDRAWAL,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        withdrawal.notes = Some("e-Transfer: Me CIBC".to_string());
        withdrawal.description = Some("INTERAC E-TRF 1042".to_string());
        let (service, _) = convert_test_service(
            vec![withdrawal],
            &[("acc-join", "CAD"), ("acc-cibc", "CAD")],
        );

        let pair = service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "withdrawal".to_string(),
                counterpart_activity_id: None,
                counterpart_account_id: Some("acc-cibc".to_string()),
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .expect("conversion should succeed");

        assert_eq!(pair.transfer_out.id, "withdrawal");
        assert_eq!(
            pair.transfer_out.effective_type(),
            ACTIVITY_TYPE_TRANSFER_OUT
        );
        assert_eq!(
            pair.transfer_out.notes.as_deref(),
            Some("e-Transfer: Me CIBC")
        );
        // The new side starts with the same texts.
        for leg in [&pair.transfer_out, &pair.transfer_in] {
            assert_eq!(leg.description.as_deref(), Some("INTERAC E-TRF 1042"));
        }
        assert_eq!(pair.transfer_in.account_id, "acc-cibc");
        assert_eq!(pair.transfer_in.effective_type(), ACTIVITY_TYPE_TRANSFER_IN);
        assert_eq!(pair.transfer_in.amount, Some(dec!(500)));
        assert_eq!(pair.transfer_in.currency, "CAD");
        assert_eq!(
            pair.transfer_in.activity_date,
            pair.transfer_out.activity_date
        );
        assert!(pair.transfer_in.source_group_id.is_some());
        assert_eq!(
            pair.transfer_in.source_group_id,
            pair.transfer_out.source_group_id
        );
        assert_eq!(
            pair.transfer_out
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.pointer("/flow/is_external"))
                .and_then(|value| value.as_bool()),
            Some(false)
        );
    }

    #[tokio::test]
    async fn convert_to_internal_transfer_retypes_an_existing_deposit() {
        let (service, repository) = convert_test_service(
            vec![
                create_cash_transfer_activity(
                    "withdrawal",
                    "acc-join",
                    ACTIVITY_TYPE_WITHDRAWAL,
                    "2026-10-23T00:00:00Z",
                    dec!(500),
                    "CAD",
                ),
                create_cash_transfer_activity(
                    "deposit",
                    "acc-cibc",
                    ACTIVITY_TYPE_DEPOSIT,
                    "2026-10-24T00:00:00Z",
                    dec!(500),
                    "CAD",
                ),
            ],
            &[("acc-join", "CAD"), ("acc-cibc", "CAD")],
        );

        let candidates = service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "withdrawal".to_string(),
                window_days: None,
                limit: None,
                include_cash_flows: false,
            })
            .expect("a withdrawal has candidates");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].activity.id, "deposit");

        let pair = service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "withdrawal".to_string(),
                counterpart_activity_id: Some("deposit".to_string()),
                counterpart_account_id: None,
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .expect("conversion should succeed");

        assert_eq!(pair.transfer_in.id, "deposit");
        assert_eq!(pair.transfer_in.effective_type(), ACTIVITY_TYPE_TRANSFER_IN);
        // The deposit keeps its own posting date.
        assert_eq!(
            pair.transfer_in.activity_date,
            parse_test_activity_datetime("2026-10-24T00:00:00Z")
        );
        assert_eq!(repository.activities.lock().unwrap().len(), 2);
    }

    fn card_and_bank_accounts() -> Vec<Account> {
        let mut card = create_test_account("card", "CAD");
        card.account_type = crate::accounts::account_types::CREDIT_CARD.to_string();
        vec![card, create_test_account("bank", "CAD")]
    }

    #[tokio::test]
    async fn convert_to_internal_transfer_turns_a_card_credit_into_its_payment() {
        let mut card_credit = create_cash_transfer_activity(
            "card-credit",
            "card",
            ACTIVITY_TYPE_CREDIT,
            "2026-11-01T00:00:00Z",
            dec!(450),
            "CAD",
        );
        card_credit.subtype = Some("REFUND".to_string());
        let (service, _) = convert_test_service_with_accounts(
            vec![
                card_credit,
                create_cash_transfer_activity(
                    "bank-withdrawal",
                    "bank",
                    ACTIVITY_TYPE_WITHDRAWAL,
                    "2026-11-01T00:00:00Z",
                    dec!(450),
                    "CAD",
                ),
                create_cash_transfer_activity(
                    "bank-credit",
                    "bank",
                    ACTIVITY_TYPE_CREDIT,
                    "2026-11-01T00:00:00Z",
                    dec!(450),
                    "CAD",
                ),
            ],
            card_and_bank_accounts(),
        );

        let candidates = service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "card-credit".to_string(),
                window_days: None,
                limit: None,
                include_cash_flows: false,
            })
            .expect("a card credit has candidates");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].activity.id, "bank-withdrawal");

        let pair = service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "card-credit".to_string(),
                counterpart_activity_id: Some("bank-withdrawal".to_string()),
                counterpart_account_id: None,
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .expect("a card credit becomes the card's payment");
        assert_eq!(pair.transfer_in.id, "card-credit");
        assert_eq!(pair.transfer_in.effective_type(), ACTIVITY_TYPE_TRANSFER_IN);
        assert_eq!(pair.transfer_out.id, "bank-withdrawal");
        assert_eq!(
            pair.transfer_out.effective_type(),
            ACTIVITY_TYPE_TRANSFER_OUT
        );

        // A bank account's credit is income or a refund, never a payment.
        assert!(service
            .find_transfer_match_candidates(TransferMatchCandidateRequest {
                activity_id: "bank-credit".to_string(),
                window_days: None,
                limit: None,
                include_cash_flows: false,
            })
            .is_err());
        assert!(service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "bank-credit".to_string(),
                counterpart_activity_id: None,
                counterpart_account_id: Some("card".to_string()),
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .is_err());
    }

    #[tokio::test]
    async fn cash_transfer_candidates_include_cash_flows_only_when_asked() {
        let (service, _) = convert_test_service_with_accounts(
            vec![
                create_cash_transfer_activity(
                    "card-payment",
                    "card",
                    ACTIVITY_TYPE_TRANSFER_IN,
                    "2026-11-01T00:00:00Z",
                    dec!(450),
                    "CAD",
                ),
                create_cash_transfer_activity(
                    "bank-withdrawal",
                    "bank",
                    ACTIVITY_TYPE_WITHDRAWAL,
                    "2026-11-01T00:00:00Z",
                    dec!(450),
                    "CAD",
                ),
                // A withdrawal carrying a security cannot be converted.
                Activity {
                    asset_id: Some("AAPL".to_string()),
                    ..create_cash_transfer_activity(
                        "bank-share-withdrawal",
                        "bank",
                        ACTIVITY_TYPE_WITHDRAWAL,
                        "2026-11-01T00:00:00Z",
                        dec!(450),
                        "CAD",
                    )
                },
            ],
            card_and_bank_accounts(),
        );
        let candidates = |include_cash_flows| {
            service
                .find_transfer_match_candidates(TransferMatchCandidateRequest {
                    activity_id: "card-payment".to_string(),
                    window_days: None,
                    limit: None,
                    include_cash_flows,
                })
                .expect("a transfer has candidates")
        };
        assert!(candidates(false).is_empty());
        let with_cash_flows = candidates(true);
        assert_eq!(with_cash_flows.len(), 1);
        assert_eq!(with_cash_flows[0].activity.id, "bank-withdrawal");

        let pair = service
            .convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "card-payment".to_string(),
                counterpart_activity_id: Some("bank-withdrawal".to_string()),
                counterpart_account_id: None,
                counterpart_amount: None,
                split_review: None,
            })
            .await
            .expect("the payment pairs with the bank's withdrawal");
        assert_eq!(pair.transfer_in.id, "card-payment");
        assert_eq!(pair.transfer_out.id, "bank-withdrawal");
        assert_eq!(
            pair.transfer_out.effective_type(),
            ACTIVITY_TYPE_TRANSFER_OUT
        );
    }

    #[tokio::test]
    async fn convert_to_internal_transfer_rejects_invalid_other_sides() {
        let mut linked = create_cash_transfer_activity(
            "linked-in",
            "acc-cibc",
            ACTIVITY_TYPE_TRANSFER_IN,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        linked.source_group_id = Some("group-1".to_string());
        let mut linked_out = create_cash_transfer_activity(
            "linked-out",
            "acc-usd",
            ACTIVITY_TYPE_TRANSFER_OUT,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        linked_out.source_group_id = Some("group-1".to_string());
        let mut draft_deposit = create_cash_transfer_activity(
            "draft-deposit",
            "acc-cibc",
            ACTIVITY_TYPE_DEPOSIT,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        draft_deposit.status = crate::activities::ActivityStatus::Draft;
        let mut void_withdrawal = create_cash_transfer_activity(
            "void-withdrawal",
            "acc-join",
            ACTIVITY_TYPE_WITHDRAWAL,
            "2026-10-23T00:00:00Z",
            dec!(500),
            "CAD",
        );
        void_withdrawal.status = crate::activities::ActivityStatus::Void;
        let (service, repository) = convert_test_service(
            vec![
                create_cash_transfer_activity(
                    "withdrawal",
                    "acc-join",
                    ACTIVITY_TYPE_WITHDRAWAL,
                    "2026-10-23T00:00:00Z",
                    dec!(500),
                    "CAD",
                ),
                create_cash_transfer_activity(
                    "other-withdrawal",
                    "acc-cibc",
                    ACTIVITY_TYPE_WITHDRAWAL,
                    "2026-10-23T00:00:00Z",
                    dec!(500),
                    "CAD",
                ),
                linked,
                linked_out,
                draft_deposit,
                void_withdrawal,
            ],
            &[("acc-join", "CAD"), ("acc-cibc", "CAD"), ("acc-usd", "USD")],
        );
        let convert = |counterpart_activity_id: Option<&str>,
                       counterpart_account_id: Option<&str>| {
            service.convert_to_internal_transfer(ConvertToTransferRequest {
                activity_id: "withdrawal".to_string(),
                counterpart_activity_id: counterpart_activity_id.map(str::to_string),
                counterpart_account_id: counterpart_account_id.map(str::to_string),
                counterpart_amount: None,
                split_review: None,
            })
        };

        assert!(
            convert(None, Some("acc-join")).await.is_err(),
            "same account"
        );
        assert!(
            convert(None, Some("acc-usd")).await.is_err(),
            "a different currency needs the other side's amount"
        );
        assert!(
            convert(Some("other-withdrawal"), None).await.is_err(),
            "same direction"
        );
        assert!(
            convert(Some("linked-in"), None).await.is_err(),
            "already linked"
        );
        assert!(convert(None, None).await.is_err(), "no other side");
        assert!(
            convert(Some("draft-deposit"), None).await.is_err(),
            "other side not posted"
        );
        assert!(
            service
                .convert_to_internal_transfer(ConvertToTransferRequest {
                    activity_id: "void-withdrawal".to_string(),
                    counterpart_activity_id: None,
                    counterpart_account_id: Some("acc-cibc".to_string()),
                    counterpart_amount: None,
                    split_review: None,
                })
                .await
                .is_err(),
            "voided source"
        );
        let activities = repository.activities.lock().unwrap();
        assert_eq!(activities.len(), 6);
        assert!(activities.iter().any(|activity| activity.id == "withdrawal"
            && activity.activity_type == ACTIVITY_TYPE_WITHDRAWAL));
    }

    #[tokio::test]
    async fn save_internal_transfer_pair_same_currency_uses_source_amount() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-from", "USD"));
        account_service.add_account(create_test_account("acc-to", "USD"));

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: None,
                transfer_in_id: None,
                source_group_id: None,
                from_account_id: "acc-from".to_string(),
                to_account_id: "acc-to".to_string(),
                activity_date: "2026-06-03T20:20:00Z".to_string(),
                source_amount: Some(dec!(100)),
                destination_amount: Some(dec!(90)),
                source_currency: "HKD".to_string(),
                destination_currency: "HKD".to_string(),
                fx_rate: Some(dec!(0.9)),
                notes: None,
                transfer_mode: Some("cash".to_string()),
            })
            .await
            .expect("pair create should succeed");

        assert_eq!(result.transfer_out.amount, Some(dec!(100)));
        assert_eq!(result.transfer_in.amount, Some(dec!(100)));
        assert_eq!(result.transfer_out.currency, "HKD");
        assert_eq!(result.transfer_in.currency, "HKD");
        assert_eq!(result.transfer_in.fx_rate, None);
    }

    #[tokio::test]
    async fn save_internal_transfer_pair_update_preserves_leg_currencies_and_lifecycle() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-twd", "TWD"));
        account_service.add_account(create_test_account("acc-usd", "USD"));

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let created = activity_service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: None,
                transfer_in_id: None,
                source_group_id: None,
                from_account_id: "acc-twd".to_string(),
                to_account_id: "acc-usd".to_string(),
                activity_date: "2026-06-03T20:20:00Z".to_string(),
                source_amount: Some(dec!(1000)),
                destination_amount: Some(dec!(31.20)),
                source_currency: "TWD".to_string(),
                destination_currency: "USD".to_string(),
                fx_rate: Some(dec!(0.0312)),
                notes: None,
                transfer_mode: Some("cash".to_string()),
            })
            .await
            .expect("pair create should succeed");

        {
            let mut activities = activity_repository.activities.lock().unwrap();
            for activity in activities.iter_mut() {
                if activity.id == created.transfer_out.id {
                    activity.status = ActivityStatus::Draft;
                    activity.needs_review = true;
                    activity.fee = Some(dec!(3));
                    activity.fx_rate = Some(dec!(2));
                } else if activity.id == created.transfer_in.id {
                    activity.status = ActivityStatus::Draft;
                    activity.needs_review = true;
                    activity.fee = Some(dec!(2));
                }
            }
        }

        let updated = activity_service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: Some(created.transfer_out.id.clone()),
                transfer_in_id: Some(created.transfer_in.id.clone()),
                source_group_id: None,
                from_account_id: "acc-twd".to_string(),
                to_account_id: "acc-usd".to_string(),
                activity_date: "2026-06-04T20:20:00Z".to_string(),
                source_amount: Some(dec!(2000)),
                destination_amount: Some(dec!(62.40)),
                source_currency: "TWD".to_string(),
                destination_currency: "USD".to_string(),
                fx_rate: Some(dec!(0.0312)),
                notes: Some("Updated".to_string()),
                transfer_mode: Some("cash".to_string()),
            })
            .await
            .expect("pair update should succeed");

        assert_eq!(updated.transfer_out.currency, "TWD");
        assert_eq!(updated.transfer_out.amount, Some(dec!(2000)));
        assert_eq!(updated.transfer_in.currency, "USD");
        assert_eq!(updated.transfer_in.amount, Some(dec!(62.40)));
        assert_eq!(updated.transfer_out.status, ActivityStatus::Draft);
        assert_eq!(updated.transfer_in.status, ActivityStatus::Draft);
        assert!(updated.transfer_out.needs_review);
        assert!(updated.transfer_in.needs_review);
        assert_eq!(updated.transfer_out.fee, Some(dec!(3)));
        assert_eq!(updated.transfer_in.fee, Some(dec!(2)));
        assert_eq!(updated.transfer_out.fx_rate, Some(dec!(2)));
        for leg in [&updated.transfer_out, &updated.transfer_in] {
            assert_eq!(leg.activity_date, utc("2026-06-04T20:20:00Z"));
            assert_eq!(leg.notes.as_deref(), Some("Updated"));
        }
    }

    fn independent_transfer_fixture() -> (
        ActivityService,
        Arc<MockActivityRepository>,
        InternalTransferPairRequest,
    ) {
        let accounts = Arc::new(MockAccountService::new());
        accounts.add_account(create_test_account("from", "USD"));
        accounts.add_account(create_test_account("to", "USD"));
        accounts.add_account(create_test_account("other", "EUR"));
        let repository = Arc::new(MockActivityRepository::new());
        let service = ActivityService::new(
            repository.clone(),
            accounts,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let request = InternalTransferPairRequest {
            description: None,
            split_review: None,
            edited_activity_id: None,
            transfer_out_id: None,
            transfer_in_id: None,
            source_group_id: None,
            from_account_id: "from".into(),
            to_account_id: "to".into(),
            activity_date: "2026-06-03T20:20:00Z".into(),
            source_amount: Some(dec!(780)),
            destination_amount: Some(dec!(100)),
            source_currency: "HKD".into(),
            destination_currency: "USD".into(),
            fx_rate: Some(dec!(99)),
            notes: None,
            transfer_mode: Some("cash".into()),
        };
        (service, repository, request)
    }

    #[tokio::test]
    async fn same_account_fx_transfer_creates_neutral_cash_legs() {
        let (service, repository, mut request) = independent_transfer_fixture();
        request.to_account_id = request.from_account_id.clone();
        let result = service.save_internal_transfer_pair(request).await.unwrap();
        assert_eq!(
            result.transfer_out.account_id,
            result.transfer_in.account_id
        );
        assert_eq!(result.transfer_out.amount, Some(dec!(780)));
        assert_eq!(result.transfer_in.amount, Some(dec!(100)));
        assert_eq!(result.transfer_out.currency, "HKD");
        assert_eq!(result.transfer_in.currency, "USD");
        assert_eq!(
            result.transfer_out.source_group_id,
            result.transfer_in.source_group_id
        );
        assert!(result.transfer_out.fx_rate.is_none());
        assert!(result.transfer_in.fx_rate.is_none());
        assert!(
            crate::activities::is_contribution_neutral_same_account_cash_fx_conversion(
                &result.transfer_in,
                &result.transfer_out,
            )
        );
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn same_account_fx_transfer_rejects_invalid_pairs_before_writing() {
        for (source, destination, mode, destination_amount) in [
            ("USD", "USD", "cash", Some(dec!(100))),
            ("usd", " USD ", "cash", Some(dec!(100))),
            ("GBp", "GBP", "cash", Some(dec!(100))),
            ("GBX", "GBP", "cash", Some(dec!(100))),
            ("HKD", "USD", "securities", Some(dec!(100))),
            ("HKD", "USD", "cash", None),
            ("HKD", "USD", "cash", Some(Decimal::ZERO)),
        ] {
            let (service, repository, mut request) = independent_transfer_fixture();
            request.to_account_id = request.from_account_id.clone();
            request.source_currency = source.into();
            request.destination_currency = destination.into();
            request.transfer_mode = Some(mode.into());
            request.destination_amount = destination_amount;
            assert!(service.save_internal_transfer_pair(request).await.is_err());
            assert!(repository.get_activities().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn same_account_fx_transfer_edits_both_legs_without_using_valuation_rates() {
        for via_bulk in [false, true] {
            let (service, repository, mut request) = independent_transfer_fixture();
            request.to_account_id = request.from_account_id.clone();
            let created = service
                .save_internal_transfer_pair(request.clone())
                .await
                .unwrap();
            for leg in repository.activities.lock().unwrap().iter_mut() {
                leg.fx_rate = Some(dec!(99));
            }
            let mut update =
                create_test_activity_update(&created.transfer_out.id, "from", None, "HKD");
            update.activity_type = "TRANSFER_OUT".into();
            update.amount = Some(Some(dec!(1560)));
            if via_bulk {
                let result = service
                    .bulk_mutate_activities(ActivityBulkMutationRequest {
                        creates: vec![],
                        updates: vec![update],
                        delete_ids: vec![],
                    })
                    .await
                    .unwrap();
                assert!(result.errors.is_empty());
                assert_eq!(result.updated.len(), 2);
            } else {
                let preview = service.preview_activity_update(update.clone()).unwrap();
                assert_eq!(preview.linked.unwrap().update.amount, Some(Some(dec!(200))));
                service.update_activity(update).await.unwrap();
            }
            let incoming = repository.get_activity(&created.transfer_in.id).unwrap();
            assert_eq!(incoming.amount, Some(dec!(200)));
            assert_eq!(incoming.fx_rate, Some(dec!(99)));

            request.transfer_out_id = Some(created.transfer_out.id);
            request.transfer_in_id = Some(created.transfer_in.id);
            request.source_amount = Some(dec!(100));
            request.destination_amount = Some(dec!(92));
            request.source_currency = "USD".into();
            request.destination_currency = "EUR".into();
            let edited = service.save_internal_transfer_pair(request).await.unwrap();
            assert_eq!(edited.transfer_out.amount, Some(dec!(100)));
            assert_eq!(edited.transfer_in.amount, Some(dec!(92)));
            assert!(edited.transfer_in.fx_rate.is_none());
            assert!(edited.transfer_out.fx_rate.is_none());
            assert!(
                crate::activities::is_contribution_neutral_same_account_cash_fx_conversion(
                    &edited.transfer_in,
                    &edited.transfer_out,
                )
            );
        }
    }

    #[tokio::test]
    async fn imported_internal_fx_pair_edits_use_the_pair_ratio_like_manual_ones() {
        let (service, repository, mut request) = independent_transfer_fixture();
        request.to_account_id = request.from_account_id.clone();
        let created = service.save_internal_transfer_pair(request).await.unwrap();
        // Legs from a CSV import, linked as internal: the source must not
        // change how a single-leg amount edit reaches the other leg.
        for leg in repository.activities.lock().unwrap().iter_mut() {
            leg.source_system = Some("CSV".into());
            leg.fx_rate = Some(dec!(99));
        }
        let mut update = create_test_activity_update(&created.transfer_out.id, "from", None, "HKD");
        update.activity_type = "TRANSFER_OUT".into();
        update.amount = Some(Some(dec!(1560)));
        service.update_activity(update).await.unwrap();

        let outgoing = repository.get_activity(&created.transfer_out.id).unwrap();
        let incoming = repository.get_activity(&created.transfer_in.id).unwrap();
        assert_eq!(incoming.amount, Some(dec!(200)));
        assert!(
            crate::activities::is_contribution_neutral_same_account_cash_fx_conversion(
                &incoming, &outgoing,
            )
        );
    }

    #[tokio::test]
    async fn same_account_fx_transfer_guards_single_leg_reclassification_and_deletes_as_a_pair() {
        let (service, repository, mut request) = independent_transfer_fixture();
        let sink = Arc::new(MockDomainEventSink::new());
        let service = service.with_event_sink(sink.clone());
        request.to_account_id = request.from_account_id.clone();
        let created = service.save_internal_transfer_pair(request).await.unwrap();
        for (currency, account, kind, asset) in [
            ("USD", "from", "TRANSFER_OUT", None),
            ("HKD", "other", "TRANSFER_OUT", None),
            ("HKD", "from", "DEPOSIT", None),
            ("HKD", "from", "TRANSFER_OUT", Some("AAPL")),
        ] {
            let mut update = create_test_activity_update(
                &created.transfer_out.id,
                account,
                asset.map(|symbol| AssetResolutionInput {
                    symbol: Some(symbol.into()),
                    ..Default::default()
                }),
                currency,
            );
            update.activity_type = kind.into();
            update.amount = Some(Some(dec!(1560)));
            assert!(service.update_activity(update).await.is_err());
            assert_eq!(
                repository
                    .get_activity(&created.transfer_in.id)
                    .unwrap()
                    .amount,
                Some(dec!(100))
            );
        }
        service
            .delete_activity(created.transfer_in.id)
            .await
            .unwrap();
        assert!(repository.get_activities().unwrap().is_empty());
        assert_eq!(sink.events().len(), 2);
        for event in sink.events() {
            if let DomainEvent::ActivitiesChanged {
                account_ids,
                mut currencies,
                ..
            } = event
            {
                assert_eq!(account_ids, vec!["from"]);
                currencies.sort();
                assert_eq!(currencies, vec!["HKD", "USD"]);
            } else {
                panic!("unexpected event");
            }
        }
    }

    #[tokio::test]
    async fn independent_cash_transfer_normalizes_units_and_uses_amounts_without_balance_checks() {
        for (source, destination, expected_source, expected_amount) in [
            ("HKD", "USD", "HKD", dec!(780)),
            ("USD", "HKD", "USD", dec!(780)),
            ("HKD", "EUR", "HKD", dec!(780)),
            ("GBp", "USD", "GBP", dec!(7.8)),
            ("GBX", "GBP", "GBP", dec!(7.8)),
            ("POINTS", "USD", "POINTS", dec!(780)),
        ] {
            let (service, repository, mut request) = independent_transfer_fixture();
            request.source_currency = source.into();
            request.destination_currency = destination.into();
            let saved = service.save_internal_transfer_pair(request).await.unwrap();
            assert_eq!(saved.transfer_out.currency, expected_source);
            assert_eq!(saved.transfer_out.amount, Some(expected_amount));
            assert_eq!(
                saved.transfer_in.amount,
                Some(if expected_source == destination {
                    expected_amount
                } else {
                    dec!(100)
                })
            );
            assert!(saved.transfer_out.fx_rate.is_none());
            assert!(saved.transfer_in.fx_rate.is_none());
            // There are no deposits, balances or market quotes in this fixture.
            assert_eq!(repository.get_activities().unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn independent_cash_transfer_preserves_valuation_overrides_until_their_pair_changes() {
        let (service, repository, mut request) = independent_transfer_fixture();
        let created = service
            .save_internal_transfer_pair(request.clone())
            .await
            .unwrap();
        for row in repository.activities.lock().unwrap().iter_mut() {
            row.fx_rate = Some(dec!(0.125));
        }
        request.transfer_out_id = Some(created.transfer_out.id);
        request.transfer_in_id = Some(created.transfer_in.id);
        request.notes = Some("notes only".into());
        let unchanged = service
            .save_internal_transfer_pair(request.clone())
            .await
            .unwrap();
        assert_eq!(unchanged.transfer_out.fx_rate, Some(dec!(0.125)));
        assert_eq!(unchanged.transfer_in.fx_rate, Some(dec!(0.125)));
        assert_eq!(unchanged.transfer_in.amount, Some(dec!(100)));
        request.source_currency = "GBP".into();
        request.to_account_id = "other".into();
        let changed = service.save_internal_transfer_pair(request).await.unwrap();
        assert!(changed.transfer_out.fx_rate.is_none());
        assert!(changed.transfer_in.fx_rate.is_none());
    }

    #[tokio::test]
    async fn independent_cash_transfer_rejects_single_and_explicit_bulk_currency_changes_atomically(
    ) {
        let (service, repository, request) = independent_transfer_fixture();
        let created = service.save_internal_transfer_pair(request).await.unwrap();
        for account_change in [false, true] {
            let mut outgoing =
                create_test_activity_update(&created.transfer_out.id, "from", None, "HKD");
            outgoing.activity_type = "TRANSFER_OUT".into();
            if account_change {
                outgoing.account_id = "other".into();
            } else {
                outgoing.currency = "EUR".into();
            }
            assert!(service
                .update_activity(outgoing.clone())
                .await
                .unwrap_err()
                .to_string()
                .contains("pair editor"));
            let mut incoming =
                create_test_activity_update(&created.transfer_in.id, "to", None, "USD");
            incoming.activity_type = "TRANSFER_IN".into();
            incoming.amount = Some(Some(dec!(123)));
            let result = service
                .bulk_mutate_activities(ActivityBulkMutationRequest {
                    creates: vec![],
                    updates: vec![outgoing, incoming],
                    delete_ids: vec![],
                })
                .await
                .unwrap();
            assert!(!result.errors.is_empty());
            assert!(result.updated.is_empty());
        }
        assert_eq!(
            repository
                .get_activity(&created.transfer_in.id)
                .unwrap()
                .amount,
            Some(dec!(100))
        );
        assert_eq!(
            repository
                .get_activity(&created.transfer_out.id)
                .unwrap()
                .currency,
            "HKD"
        );
    }

    #[tokio::test]
    async fn pair_editor_converts_a_cash_pair_to_a_securities_transfer_in_one_bulk_update() {
        let accounts = Arc::new(MockAccountService::new());
        accounts.add_account(create_test_account("from", "USD"));
        accounts.add_account(create_test_account("to", "USD"));
        accounts.add_account(create_test_account("other", "EUR"));
        let assets = Arc::new(MockAssetService::new());
        assets.add_asset(create_test_asset("asset-aapl", "USD"));
        let repository = Arc::new(MockActivityRepository::new());
        let service = ActivityService::new(
            repository.clone(),
            accounts,
            assets,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        // A cash pair in a currency neither account uses, which only the new
        // independent currencies allow.
        let (_, _, request) = independent_transfer_fixture();
        let created = service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                split_review: None,
                destination_currency: "HKD".into(),
                destination_amount: Some(dec!(780)),
                ..request
            })
            .await
            .unwrap();

        // The pair editor's securities save: both legs, in their account
        // currencies, with the incoming leg moved to another account.
        let securities_leg = |id: &str, account: &str, currency: &str, activity_type: &str| {
            let mut update = create_test_activity_update(
                id,
                account,
                Some(AssetResolutionInput {
                    id: Some("asset-aapl".into()),
                    ..Default::default()
                }),
                currency,
            );
            update.activity_type = activity_type.into();
            update.quantity = Some(Some(dec!(10)));
            update
        };
        let result = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![
                    securities_leg(&created.transfer_out.id, "from", "USD", "TRANSFER_OUT"),
                    securities_leg(&created.transfer_in.id, "other", "EUR", "TRANSFER_IN"),
                ],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let transfer_out = repository.get_activity(&created.transfer_out.id).unwrap();
        let transfer_in = repository.get_activity(&created.transfer_in.id).unwrap();
        assert_eq!(transfer_out.asset_id.as_deref(), Some("asset-aapl"));
        assert_eq!(transfer_in.asset_id.as_deref(), Some("asset-aapl"));
        assert_eq!(transfer_in.account_id, "other");
        assert_eq!(transfer_in.currency, "EUR");

        // A single leg is still not converted on its own.
        let created = service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                split_review: None,
                activity_date: "2026-06-04T20:20:00Z".into(),
                ..independent_transfer_fixture().2
            })
            .await
            .unwrap();
        let result = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![securities_leg(
                    &created.transfer_in.id,
                    "other",
                    "EUR",
                    "TRANSFER_IN",
                )],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(result.errors[0].message.contains("pair editor"));
    }

    #[tokio::test]
    async fn independent_cash_transfer_amount_edits_ignore_valuation_rates_and_preserve_explicit_legs(
    ) {
        let (service, repository, request) = independent_transfer_fixture();
        let created = service.save_internal_transfer_pair(request).await.unwrap();
        for row in repository.activities.lock().unwrap().iter_mut() {
            row.fx_rate = Some(dec!(7.8));
        }
        let mut outgoing =
            create_test_activity_update(&created.transfer_out.id, "from", None, "HKD");
        outgoing.activity_type = "TRANSFER_OUT".into();
        outgoing.amount = Some(Some(dec!(1560)));
        service.update_activity(outgoing.clone()).await.unwrap();
        assert_eq!(
            repository
                .get_activity(&created.transfer_in.id)
                .unwrap()
                .amount,
            Some(dec!(200))
        );
        let mut incoming = create_test_activity_update(&created.transfer_in.id, "to", None, "USD");
        incoming.activity_type = "TRANSFER_IN".into();
        incoming.amount = Some(Some(dec!(200)));
        incoming.fx_rate = Some(Some(dec!(123)));
        service.update_activity(incoming.clone()).await.unwrap();
        assert_eq!(
            repository
                .get_activity(&created.transfer_out.id)
                .unwrap()
                .amount,
            Some(dec!(1560))
        );
        incoming.amount = Some(Some(dec!(50)));
        service.update_activity(incoming.clone()).await.unwrap();
        assert_eq!(
            repository
                .get_activity(&created.transfer_out.id)
                .unwrap()
                .amount,
            Some(dec!(390))
        );
        outgoing.amount = Some(Some(dec!(2000)));
        incoming.amount = Some(Some(dec!(300)));
        let result = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![outgoing, incoming],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(result.errors.is_empty());
        assert_eq!(
            repository
                .get_activity(&created.transfer_out.id)
                .unwrap()
                .amount,
            Some(dec!(2000))
        );
        assert_eq!(
            repository
                .get_activity(&created.transfer_in.id)
                .unwrap()
                .amount,
            Some(dec!(300))
        );
    }

    #[tokio::test]
    async fn legacy_pair_with_a_stored_execution_rate_keeps_it_through_leg_edits() {
        let (service, repository, request) = independent_transfer_fixture();
        let created = service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                split_review: None,
                to_account_id: "other".into(),
                source_amount: Some(dec!(1000)),
                destination_amount: Some(dec!(920)),
                source_currency: "USD".into(),
                destination_currency: "EUR".into(),
                ..request
            })
            .await
            .unwrap();
        // Saved before independent currencies: each leg in its account's
        // currency, with the execution rate on the incoming leg.
        for row in repository.activities.lock().unwrap().iter_mut() {
            if row.id == created.transfer_in.id {
                row.fx_rate = Some(dec!(0.92));
            }
        }
        let mut outgoing =
            create_test_activity_update(&created.transfer_out.id, "from", None, "USD");
        outgoing.activity_type = "TRANSFER_OUT".into();
        outgoing.activity_date = "2026-06-03T20:20:00Z".into();
        outgoing.quantity = None;
        outgoing.unit_price = None;
        outgoing.fee = None;
        outgoing.amount = None;
        outgoing.notes = Some(Some("notes only".into()));
        service.update_activity(outgoing.clone()).await.unwrap();
        let incoming = repository.get_activity(&created.transfer_in.id).unwrap();
        assert_eq!(incoming.amount, Some(dec!(920)));
        assert_eq!(incoming.fx_rate, Some(dec!(0.92)));
        assert_eq!(
            repository
                .get_activity(&created.transfer_out.id)
                .unwrap()
                .amount,
            Some(dec!(1000))
        );

        outgoing.amount = Some(Some(dec!(2000)));
        service.update_activity(outgoing).await.unwrap();
        let incoming = repository.get_activity(&created.transfer_in.id).unwrap();
        assert_eq!(incoming.amount, Some(dec!(1840)));
        assert_eq!(incoming.fx_rate, Some(dec!(0.92)));
    }

    #[tokio::test]
    async fn independent_cash_transfer_invalid_legacy_amount_does_not_partially_update() {
        let (service, repository, request) = independent_transfer_fixture();
        let created = service.save_internal_transfer_pair(request).await.unwrap();
        repository
            .activities
            .lock()
            .unwrap()
            .iter_mut()
            .find(|row| row.id == created.transfer_out.id)
            .unwrap()
            .amount = Some(Decimal::ZERO);
        let mut update = create_test_activity_update(&created.transfer_out.id, "from", None, "HKD");
        update.activity_type = "TRANSFER_OUT".into();
        update.amount = Some(Some(dec!(1000)));
        let result = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert_eq!(result.errors.len(), 1);
        assert!(result.updated.is_empty());
        assert_eq!(
            repository
                .get_activity(&created.transfer_in.id)
                .unwrap()
                .amount,
            Some(dec!(100))
        );
    }

    #[tokio::test]
    async fn delete_internal_transfer_pair_deletes_both_legs_and_emits_both_accounts() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());

        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.source_group_id = Some("transfer-group".to_string());
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        transfer_out.currency = "USD".to_string();
        let mut transfer_in = create_stored_activity("transfer-in", "acc-in", None);
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.source_group_id = Some("transfer-group".to_string());
        transfer_in.metadata = Some(json!({ "flow": { "is_external": false } }));
        transfer_in.currency = "CAD".to_string();
        activity_repository.add_activity(transfer_out);
        activity_repository.add_activity(transfer_in);

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        )
        .with_event_sink(event_sink.clone());

        let deleted = activity_service
            .delete_activity("transfer-out".to_string())
            .await
            .expect("delete should cascade");

        assert_eq!(deleted.id, "transfer-out");
        assert!(activity_repository.get_activities().unwrap().is_empty());
        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DomainEvent::ActivitiesChanged {
                account_ids,
                currencies,
                ..
            } => {
                let mut account_ids = account_ids.clone();
                account_ids.sort();
                assert_eq!(account_ids, vec!["acc-in", "acc-out"]);
                let mut currencies = currencies.clone();
                currencies.sort();
                assert_eq!(currencies, vec!["CAD", "USD"]);
            }
            event => panic!("expected ActivitiesChanged event, got {event:?}"),
        }
    }

    #[tokio::test]
    async fn delete_group_with_extra_non_transfer_row_does_not_cascade() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.source_group_id = Some("provider-group".to_string());
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut transfer_in = create_stored_activity("transfer-in", "acc-in", None);
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.source_group_id = Some("provider-group".to_string());
        transfer_in.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut dividend = create_stored_activity("dividend", "acc-in", None);
        dividend.activity_type = "DIVIDEND".to_string();
        dividend.source_group_id = Some("provider-group".to_string());
        activity_repository.add_activity(transfer_out);
        activity_repository.add_activity(transfer_in);
        activity_repository.add_activity(dividend);

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        activity_service
            .delete_activity("transfer-out".to_string())
            .await
            .expect("single delete should succeed");

        let remaining: HashSet<String> = activity_repository
            .get_activities()
            .unwrap()
            .into_iter()
            .map(|activity| activity.id)
            .collect();
        assert_eq!(
            remaining,
            HashSet::from(["transfer-in".to_string(), "dividend".to_string()])
        );
    }

    #[tokio::test]
    async fn bulk_delete_expands_valid_transfer_pair() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.source_group_id = Some("transfer-group".to_string());
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut transfer_in = create_stored_activity("transfer-in", "acc-in", None);
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.source_group_id = Some("transfer-group".to_string());
        transfer_in.metadata = Some(json!({ "flow": { "is_external": false } }));
        activity_repository.add_activity(transfer_out);
        activity_repository.add_activity(transfer_in);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![],
                delete_ids: vec!["transfer-in".to_string()],
            })
            .await
            .expect("bulk delete should succeed");

        let mut deleted_ids: Vec<String> = result
            .deleted
            .into_iter()
            .map(|activity| activity.id)
            .collect();
        deleted_ids.sort();
        assert_eq!(deleted_ids, vec!["transfer-in", "transfer-out"]);
    }

    #[tokio::test]
    async fn bulk_cross_currency_pair_amount_update_uses_existing_amounts_without_fx() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        account_service.add_account(create_test_account("acc-usd", "USD"));
        account_service.add_account(create_test_account("acc-eur", "EUR"));

        let mut transfer_out = create_stored_activity("transfer-out", "acc-usd", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.source_group_id = Some("transfer-group".to_string());
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        transfer_out.currency = "USD".to_string();
        transfer_out.amount = Some(dec!(100));
        let mut transfer_in = create_stored_activity("transfer-in", "acc-eur", None);
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.source_group_id = Some("transfer-group".to_string());
        transfer_in.metadata = Some(json!({ "flow": { "is_external": false } }));
        transfer_in.currency = "EUR".to_string();
        transfer_in.amount = Some(dec!(98));
        transfer_in.fx_rate = None;
        activity_repository.add_activity(transfer_out);
        activity_repository.add_activity(transfer_in);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );
        let mut update = create_test_activity_update("transfer-out", "acc-usd", None, "USD");
        update.activity_type = "TRANSFER_OUT".to_string();
        update.amount = Some(Some(dec!(110)));

        let result = activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .expect("bulk mutation should return structured errors");

        assert!(result.errors.is_empty());
        assert_eq!(result.updated.len(), 2);
        let incoming = result
            .updated
            .iter()
            .find(|row| row.id == "transfer-in")
            .unwrap();
        assert_eq!(incoming.amount, Some(dec!(107.8)));
    }

    #[tokio::test]
    async fn bulk_update_event_uses_old_activity_date_when_moved_later() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());

        account_service.add_account(create_test_account("acc-usd", "USD"));

        let old_date = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let new_date = DateTime::parse_from_rfc3339("2026-02-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut activity = create_stored_activity("cash-activity", "acc-usd", None);
        activity.activity_type = "DEPOSIT".to_string();
        activity.activity_date = old_date;
        activity.quantity = None;
        activity.unit_price = None;
        activity.amount = Some(dec!(100));
        activity_repository.add_activity(activity);

        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        )
        .with_event_sink(event_sink.clone());

        activity_service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![ActivityUpdate {
                    description: None,
                    unlink_transfer_pair_id: None,
                    split_review: None,
                    id: "cash-activity".to_string(),
                    account_id: "acc-usd".to_string(),
                    asset: None,
                    activity_type: "DEPOSIT".to_string(),
                    subtype: None,
                    activity_date: new_date.to_rfc3339(),
                    quantity: Some(None),
                    unit_price: Some(None),
                    currency: "USD".to_string(),
                    fee: Some(Some(dec!(0))),
                    tax: None,
                    amount: Some(Some(dec!(125))),
                    status: None,
                    needs_review: None,
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                }],
                delete_ids: vec![],
            })
            .await
            .expect("bulk update should succeed");

        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DomainEvent::ActivitiesChanged {
                earliest_activity_at_utc,
                ..
            } => assert_eq!(*earliest_activity_at_utc, Some(old_date)),
            event => panic!("expected ActivitiesChanged event, got {event:?}"),
        }
    }

    fn legacy_trade_import_fixture(
        activity_type: &str,
    ) -> (ActivityService, Arc<MockActivityRepository>, ActivityImport) {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "EUR"));
        account_service.add_account(create_test_account("acc-2", "EUR"));
        let asset_service = Arc::new(MockAssetService::new());
        let mut asset = create_test_asset_with_instrument(
            "asset-custom",
            "CUSTOM",
            None,
            Some(InstrumentType::Equity),
            "EUR",
        );
        asset.quote_mode = QuoteMode::Manual;
        asset_service.add_asset(asset);

        let mut stored = create_stored_activity("legacy-trade", "acc-1", Some("asset-custom"));
        stored.activity_type = activity_type.to_string();
        stored.activity_date = parse_test_activity_datetime("2024-01-15T06:11:20Z");
        stored.quantity = Some(dec!(7));
        stored.unit_price = Some(dec!(15));
        stored.currency = "EUR".to_string();
        stored.source_system = Some("MANUAL".to_string());
        stored.amount = None;
        stored.idempotency_key = Some(crate::activities::compute_activity_idempotency_key(
            &stored, None,
        ));
        // The final-cash migration fills a legacy NULL amount without rewriting its key.
        stored.amount = Some(dec!(105));
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.activities.lock().unwrap().push(stored);

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15T06:11:20+00:00".to_string(),
            symbol: "CUSTOM".to_string(),
            activity_type: activity_type.to_string(),
            quantity: Some(dec!(7)),
            unit_price: Some(dec!(15)),
            currency: "EUR".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(105)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("EUR".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MANUAL".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: Some("asset-custom".to_string()),
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };
        (activity_service, activity_repository, import)
    }

    #[tokio::test]
    async fn test_check_import_detects_legacy_trade_with_exported_amount() {
        for activity_type in ["BUY", "SELL"] {
            let (service, _, mut import) = legacy_trade_import_fixture(activity_type);
            // Exercise asset resolution as in a CSV containing only the symbol.
            import.asset_id = None;
            let checked = service.check_activities_import(vec![import]).await.unwrap();
            assert!(checked[0].is_valid);
            assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("legacy-trade"));
        }
    }

    #[tokio::test]
    async fn test_import_skips_legacy_trade_with_exported_amount() {
        for activity_type in ["BUY", "SELL"] {
            let (service, repository, import) = legacy_trade_import_fixture(activity_type);
            let original_key = repository.get_activities().unwrap()[0]
                .idempotency_key
                .clone();
            let result = service.import_activities(vec![import]).await.unwrap();
            assert!(result.summary.success);
            assert_eq!(result.summary.imported, 0);
            assert_eq!(result.summary.duplicates, 1);
            assert_eq!(
                result.activities[0].duplicate_of_id.as_deref(),
                Some("legacy-trade")
            );
            let stored = repository.get_activities().unwrap();
            assert_eq!(stored.len(), 1);
            assert_eq!(stored[0].idempotency_key, original_key);
            assert_eq!(stored[0].amount, Some(dec!(105)));
        }
    }

    #[tokio::test]
    async fn test_legacy_trade_import_keeps_different_amounts_and_accounts_distinct() {
        for activity_type in ["BUY", "SELL"] {
            for different_account in [false, true] {
                let (service, repository, mut import) = legacy_trade_import_fixture(activity_type);
                if different_account {
                    import.account_id = Some("acc-2".to_string());
                } else {
                    import.amount = Some(dec!(104));
                }
                let checked = service
                    .check_activities_import(vec![import.clone()])
                    .await
                    .unwrap();
                assert!(checked[0].is_valid);
                assert!(checked[0].duplicate_of_id.is_none());
                let result = service.import_activities(vec![import]).await.unwrap();
                assert!(result.summary.success);
                assert_eq!(result.summary.duplicates, 0);
                assert_eq!(result.summary.imported, 1);
                assert_eq!(repository.get_activities().unwrap().len(), 2);
            }
        }
    }

    #[tokio::test]
    async fn test_legacy_trade_import_checks_each_amount_in_a_mixed_batch() {
        let (service, repository, import) = legacy_trade_import_fixture("SELL");
        let mut different = import.clone();
        different.amount = Some(dec!(104));
        different.line_number = Some(2);
        let imports = vec![import, different];
        let checked = service
            .check_activities_import(imports.clone())
            .await
            .unwrap();
        assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("legacy-trade"));
        assert!(checked[1].duplicate_of_id.is_none());
        let result = service.import_activities(imports).await.unwrap();
        assert!(result.summary.success);
        assert_eq!(result.summary.duplicates, 1);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_legacy_trade_import_does_not_trust_stale_keys_or_missing_totals() {
        for missing_amount in [false, true] {
            let (service, repository, import) = legacy_trade_import_fixture("SELL");
            {
                let mut stored = repository.activities.lock().unwrap();
                if missing_amount {
                    stored[0].amount = None;
                } else {
                    stored[0].quantity = Some(dec!(8));
                }
            }
            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            assert!(checked[0].duplicate_of_id.is_none());
            let result = service.import_activities(vec![import]).await.unwrap();
            assert!(result.summary.success);
            assert_eq!(result.summary.duplicates, 0);
            assert_eq!(result.summary.imported, 1);
        }
    }

    #[tokio::test]
    async fn test_legacy_trade_import_matches_final_cash_with_charges() {
        for (activity_type, final_cash) in [("BUY", dec!(108)), ("SELL", dec!(102))] {
            let (service, repository, mut import) = legacy_trade_import_fixture(activity_type);
            import.fee = Some(dec!(2));
            import.tax = Some(dec!(1));
            import.amount = Some(final_cash);
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].fee = import.fee;
                stored[0].tax = import.tax;
                stored[0].amount = None;
                stored[0].idempotency_key = Some(
                    crate::activities::compute_activity_idempotency_key(&stored[0], None),
                );
                stored[0].amount = Some(final_cash);
            }
            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("legacy-trade"));
            let result = service.import_activities(vec![import]).await.unwrap();
            assert!(result.summary.success);
            assert_eq!(result.summary.duplicates, 1);
            assert_eq!(result.summary.imported, 0);
        }
    }

    #[tokio::test]
    async fn test_force_import_still_allows_legacy_trade_duplicate() {
        let (service, repository, mut import) = legacy_trade_import_fixture("SELL");
        import.force_import = true;
        let result = service.import_activities(vec![import]).await.unwrap();
        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 0);
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_import_reports_a_racing_duplicate_as_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "GBP"));
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.fail_writes_with_idempotency_conflict();
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let row = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let err = activity_service
            .import_activities(vec![row])
            .await
            .expect_err("a row stored meanwhile is a duplicate");

        assert_eq!(err.public_error().error_code, "DUPLICATE_ACTIVITY");
    }

    #[tokio::test]
    async fn test_import_skips_existing_hard_duplicates_before_insert() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .expect("valid date")
            .with_timezone(&Utc);
        let existing_key = crate::activities::compute_idempotency_key(
            "acc-1",
            "BUY",
            &date,
            Some("VWRL@XLON"),
            Some(dec!(1)),
            Some(dec!(100)),
            Some(dec!(100)),
            None,
            "GBP",
            None,
            None,
        );
        activity_repository
            .activities
            .lock()
            .unwrap()
            .push(Activity {
                description: None,
                id: "existing-dup".to_string(),
                account_id: "acc-1".to_string(),
                asset_id: None,
                activity_type: "BUY".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(100)),
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "GBP".to_string(),
                fx_rate: None,
                notes: None,
                metadata: None,
                source_system: Some("CSV".to_string()),
                source_record_id: None,
                source_group_id: None,
                idempotency_key: Some(existing_key),
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            });

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let duplicate = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![duplicate])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.duplicates, 1);
        assert_eq!(result.summary.skipped, 1);
        assert_eq!(
            result.activities[0].duplicate_of_id.as_deref(),
            Some("existing-dup")
        );

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 1, "duplicate row should not be inserted");
    }

    #[tokio::test]
    async fn test_import_skips_within_batch_duplicates_before_insert() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![
                import.clone(),
                ActivityImport {
                    line_number: Some(2),
                    ..import
                },
            ])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 1);
        assert_eq!(result.summary.skipped, 1);
        assert_eq!(result.activities[1].duplicate_of_line_number, Some(1));

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(
            stored.len(),
            1,
            "within-batch duplicate should not be inserted"
        );
    }

    // ==========================================================================
    // force_import Tests
    // ==========================================================================

    /// Test: force_import=true bypasses DB duplicate detection and inserts the row.
    /// The idempotency key is nulled out so the DB unique constraint is not violated.
    #[tokio::test]
    async fn test_import_force_import_bypasses_existing_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .expect("valid date")
            .with_timezone(&Utc);
        let existing_key = crate::activities::compute_idempotency_key(
            "acc-1",
            "BUY",
            &date,
            Some("VWRL@XLON"),
            Some(dec!(1)),
            Some(dec!(100)),
            Some(dec!(100)),
            None,
            "GBP",
            None,
            None,
        );
        activity_repository
            .activities
            .lock()
            .unwrap()
            .push(Activity {
                description: None,
                id: "existing-dup".to_string(),
                account_id: "acc-1".to_string(),
                asset_id: None,
                activity_type: "BUY".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: Some(dec!(1)),
                unit_price: Some(dec!(100)),
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "GBP".to_string(),
                fx_rate: None,
                notes: None,
                metadata: None,
                source_system: Some("CSV".to_string()),
                source_record_id: None,
                source_group_id: None,
                idempotency_key: Some(existing_key),
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            });

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let forced = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: true,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![forced])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(
            result.summary.imported, 1,
            "force_import row should be inserted"
        );
        assert_eq!(
            result.summary.duplicates, 0,
            "force_import row should not count as duplicate"
        );

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(
            stored.len(),
            2,
            "both existing and force-imported rows should exist"
        );

        // The force-imported row should have a NULL idempotency key
        let new_row = stored
            .iter()
            .find(|a| a.id != "existing-dup")
            .expect("new row");
        assert!(
            new_row.idempotency_key.is_none(),
            "force-imported row should have NULL idempotency key"
        );
    }

    /// Test: force_import=true bypasses within-batch duplicate detection.
    /// Both identical rows are inserted, each with a NULL idempotency key.
    #[tokio::test]
    async fn test_import_force_import_bypasses_within_batch_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let base = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        // First row: normal import. Second row: identical but force_import=true.
        let result = activity_service
            .import_activities(vec![
                base.clone(),
                ActivityImport {
                    line_number: Some(2),
                    force_import: true,
                    is_external: None,
                    source_group_id: None,
                    ..base
                },
            ])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 2, "both rows should be inserted");
        assert_eq!(
            result.summary.duplicates, 0,
            "force_import row should not count as duplicate"
        );

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 2, "both rows should exist in the store");

        // The force-imported row should have NULL key, the first row should have a key
        let keys: Vec<Option<&str>> = stored
            .iter()
            .map(|a| a.idempotency_key.as_deref())
            .collect();
        assert!(
            keys.iter().any(|k| k.is_some()),
            "first row should have an idempotency key"
        );
        assert!(
            keys.iter().any(|k| k.is_none()),
            "force-imported row should have NULL idempotency key"
        );
    }

    /// Test: force_import=true on a non-duplicate row is a no-op — the idempotency
    /// key is preserved so future imports can still deduplicate against it.
    #[tokio::test]
    async fn test_import_force_import_noop_on_non_duplicate() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-01-15".to_string(),
            symbol: "VWRL".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            currency: "GBP".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(100)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("Vanguard FTSE All-World".to_string()),
            exchange_mic: Some("XLON".to_string()),
            quote_ccy: Some("GBP".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: true, // flag set but no duplicate exists
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![import])
            .await
            .expect("import should succeed");

        assert!(result.summary.success);
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 0);

        let stored = activity_repository
            .get_activities()
            .expect("stored activities should be readable");
        assert_eq!(stored.len(), 1);
        assert!(
            stored[0].idempotency_key.is_some(),
            "non-duplicate row should keep its idempotency key even with force_import=true"
        );
    }

    // ==========================================================================
    // Currency Normalization Tests (GBp -> GBP, etc.)
    // ==========================================================================

    /// Test: Activity with GBp currency is normalized to GBP with amount conversion
    /// When user explicitly selects GBp (pence), the backend should:
    /// 1. Convert currency GBp -> GBP
    /// 2. Multiply unit_price by 0.01 (14082 pence -> 140.82 GBP)
    /// 3. Multiply amount by 0.01
    /// 4. Multiply fee by 0.01
    #[tokio::test]
    async fn test_gbp_pence_normalization_on_create() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        // Create GBP account
        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        // LSE stock with GBp currency
        let asset = create_test_asset("SEC:AZN:XLON", "GBp");
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // User submits activity in GBp (pence) - 14082 pence per share
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:AZN:XLON".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(14082)), // 14082 pence
            currency: "GBp".to_string(),   // Pence currency
            fee: Some(dec!(999)),          // 999 pence fee
            tax: None,
            amount: Some(dec!(140820)), // 140820 pence total
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok(), "Activity creation should succeed");

        let created = result.unwrap();

        // Currency should be normalized to GBP
        assert_eq!(
            created.currency, "GBP",
            "Currency should be normalized from GBp to GBP"
        );

        // Unit price should be converted: 14082 pence * 0.01 = 140.82 GBP
        assert_eq!(
            created.unit_price,
            Some(dec!(140.82)),
            "Unit price should be converted from pence to pounds"
        );

        // Fee should be converted: 999 pence * 0.01 = 9.99 GBP
        assert_eq!(
            created.fee,
            Some(dec!(9.99)),
            "Fee should be converted from pence to pounds"
        );

        // Amount converted (140820 pence -> 1408.20 GBP) matches the derived
        // gross exactly, so the writer converts it to final: 1408.20 + 9.99.
        assert_eq!(
            created.amount,
            Some(dec!(1418.19)),
            "Gross-matching amount should be normalized and converted to final"
        );

        // Quantity should NOT be converted (shares, not currency)
        assert_eq!(
            created.quantity,
            Some(dec!(10)),
            "Quantity should remain unchanged"
        );
    }

    /// Test: Activity with GBX currency (alternative pence code) is also normalized
    #[tokio::test]
    async fn test_gbx_normalization_on_create() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let asset = create_test_asset("SEC:VOD:XLON", "GBX");
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:VOD:XLON".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(100)),
            unit_price: Some(dec!(7500)), // 7500 pence
            currency: "GBX".to_string(),  // Alternative pence code
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(750000)), // 750000 pence
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(created.currency, "GBP", "GBX should normalize to GBP");
        assert_eq!(created.unit_price, Some(dec!(75)), "7500 pence = 75 pounds");
        assert_eq!(
            created.amount,
            Some(dec!(7500)),
            "750000 pence = 7500 pounds"
        );
    }

    /// Test: Activity with ZAc (South African cents) is normalized to ZAR
    #[tokio::test]
    async fn test_zac_normalization_on_create() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "ZAR");
        account_service.add_account(account);

        let asset = create_test_asset("SEC:NPN:XJSE", "ZAc");
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:NPN:XJSE".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(50)),
            unit_price: Some(dec!(200000)), // 200000 cents = 2000 ZAR
            currency: "ZAc".to_string(),
            fee: Some(dec!(1000)), // 1000 cents = 10 ZAR
            tax: None,
            amount: Some(dec!(10000000)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(created.currency, "ZAR", "ZAc should normalize to ZAR");
        assert_eq!(
            created.unit_price,
            Some(dec!(2000)),
            "200000 cents = 2000 ZAR"
        );
        assert_eq!(created.fee, Some(dec!(10)), "1000 cents = 10 ZAR");
    }

    /// Test: Activity with regular GBP currency is NOT modified
    #[tokio::test]
    async fn test_regular_gbp_not_modified() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account);

        let asset = create_test_asset("SEC:LLOY:XLON", "GBP");
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:LLOY:XLON".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(1000)),
            unit_price: Some(dec!(0.45)), // Already in GBP
            currency: "GBP".to_string(),  // Major currency
            fee: Some(dec!(5)),
            tax: None,
            amount: Some(dec!(450)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok());

        let created = result.unwrap();
        assert_eq!(created.currency, "GBP", "GBP should remain GBP");
        assert_eq!(
            created.unit_price,
            Some(dec!(0.45)),
            "Unit price should not change for GBP"
        );
        // 450 matches the derived gross (1000 x 0.45) exactly, so the writer
        // converts it to final by adding the fee; no pence scaling happens.
        assert_eq!(
            created.amount,
            Some(dec!(455)),
            "Gross-matching amount should convert to final without scaling"
        );
        assert_eq!(created.fee, Some(dec!(5)), "Fee should not change for GBP");
    }

    // --- Bond instrument type tests ---

    #[tokio::test]
    async fn test_check_import_recognizes_bond_instrument_type() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-06-01".to_string(),
            symbol: "US912828ZT58".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(99.5)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(995)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("BOND".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(
            checked.instrument_type.as_deref(),
            Some("BOND"),
            "BOND instrument type should be preserved through check"
        );
    }

    #[tokio::test]
    async fn test_import_apply_accepts_bond_instrument_type() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let resolved = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-06-01".to_string(),
            symbol: "US912828ZT58".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(99.5)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(995)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("US Treasury Note 2.5% 2025".to_string()),
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("BOND".to_string()),
            quote_mode: Some("MANUAL".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![resolved])
            .await
            .expect("import should succeed for bond");

        assert!(
            result.summary.success,
            "bond import should succeed, got errors: {:?}",
            result.activities.first().and_then(|a| a.errors.as_ref())
        );
        assert_eq!(result.summary.imported, 1);
    }

    #[tokio::test]
    async fn test_import_apply_recognizes_bond_aliases() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        for alias in &["FIXEDINCOME", "FIXED_INCOME", "DEBT"] {
            let resolved = ActivityImport {
                payee: None,
                description: None,
                id: None,
                date: "2024-06-01".to_string(),
                symbol: "US912828ZT58".to_string(),
                activity_type: "BUY".to_string(),
                quantity: Some(dec!(10)),
                unit_price: Some(dec!(99.5)),
                currency: "USD".to_string(),
                fee: Some(dec!(0)),
                tax: None,
                amount: Some(dec!(995)),
                comment: None,
                account_id: Some("acc-1".to_string()),
                account_name: None,
                symbol_name: Some("US Treasury Note".to_string()),
                exchange_mic: None,
                quote_ccy: Some("USD".to_string()),
                instrument_type: Some(alias.to_string()),
                quote_mode: Some("MANUAL".to_string()),
                provider_id: None,
                provider_symbol: None,
                errors: None,
                warnings: None,
                duplicate_of_id: None,
                duplicate_of_line_number: None,
                is_draft: false,
                is_valid: true,
                line_number: Some(1),
                fx_rate: None,
                subtype: None,
                asset_id: None,
                isin: None,
                force_import: false,
                is_external: None,
                source_group_id: None,
                charges: None,
                source_record_id: None,
                metadata: None,
            };

            let result = activity_service
                .import_activities(vec![resolved])
                .await
                .unwrap_or_else(|_| panic!("import should succeed for alias '{}'", alias));

            assert!(
                result.summary.success,
                "bond alias '{}' should be accepted, got errors: {:?}",
                alias,
                result.activities.first().and_then(|a| a.errors.as_ref())
            );
        }
    }

    #[tokio::test]
    async fn test_check_import_bond_with_existing_asset_enriches_name_and_ccy() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Existing bond asset in the system
        let mut bond_asset = create_test_asset_with_instrument(
            "bond-uuid",
            "US912828ZT58",
            None,
            Some(InstrumentType::Bond),
            "USD",
        );
        bond_asset.name = Some("US Treasury Note 2.5% 2025".to_string());
        asset_service.add_asset(bond_asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // Import with explicit BOND instrument_type; name/ccy should be enriched from asset
        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-06-01".to_string(),
            symbol: "US912828ZT58".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(5)),
            unit_price: Some(dec!(100)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(500)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: Some("BOND".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(
            checked.instrument_type.as_deref(),
            Some("BOND"),
            "BOND instrument type should be preserved"
        );
        assert_eq!(
            checked.symbol_name.as_deref(),
            Some("US Treasury Note 2.5% 2025"),
            "symbol_name should be enriched from existing bond asset"
        );
        assert_eq!(
            checked.quote_ccy.as_deref(),
            Some("USD"),
            "quote_ccy should be enriched from existing bond asset"
        );
    }

    // --- Option instrument type tests ---

    #[tokio::test]
    async fn test_check_import_recognizes_option_instrument_type() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // AAPL Sep 18, 2026 $200 Call (OCC format)
        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-03-01".to_string(),
            symbol: "AAPL260918C00200000".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(5.50)),
            currency: "USD".to_string(),
            fee: Some(dec!(0.65)),
            tax: None,
            amount: Some(dec!(550)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("OPTION".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(
            checked.instrument_type.as_deref(),
            Some("OPTION"),
            "OPTION instrument type should be preserved through check"
        );
    }

    #[tokio::test]
    async fn test_import_apply_accepts_option_instrument_type() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // SPY June 19, 2026 $580 Put (OCC format)
        let resolved = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-03-01".to_string(),
            symbol: "SPY260619P00580000".to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(2)),
            unit_price: Some(dec!(8.35)),
            currency: "USD".to_string(),
            fee: Some(dec!(1.30)),
            tax: None,
            amount: Some(dec!(1670)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: Some("SPY Jun 19 2026 580 Put".to_string()),
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("OPTION".to_string()),
            quote_mode: Some("MARKET".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .import_activities(vec![resolved])
            .await
            .expect("import should succeed for option");

        assert!(
            result.summary.success,
            "option import should succeed, got errors: {:?}",
            result.activities.first().and_then(|a| a.errors.as_ref())
        );
        assert_eq!(result.summary.imported, 1);
    }

    #[tokio::test]
    async fn test_check_import_existing_option_asset_enriches_name() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Existing option asset
        let mut option_asset = create_test_asset_with_instrument(
            "opt-uuid",
            "AAPL260918C00200000",
            None,
            Some(InstrumentType::Option),
            "USD",
        );
        option_asset.name = Some("AAPL Sep 18 2026 200 Call".to_string());
        asset_service.add_asset(option_asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        let import = ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-04-01".to_string(),
            symbol: "AAPL260918C00200000".to_string(),
            activity_type: "SELL".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(8.00)),
            currency: "USD".to_string(),
            fee: Some(dec!(0.65)),
            tax: None,
            amount: Some(dec!(800)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: Some("OPTION".to_string()),
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        };

        let result = activity_service
            .check_activities_import(vec![import])
            .await
            .expect("import check should succeed");

        assert_eq!(result.len(), 1);
        let checked = &result[0];
        assert_eq!(
            checked.instrument_type.as_deref(),
            Some("OPTION"),
            "OPTION instrument type should be preserved"
        );
        assert_eq!(
            checked.symbol_name.as_deref(),
            Some("AAPL Sep 18 2026 200 Call"),
            "symbol_name should be enriched from existing option asset"
        );
    }

    /// Test: OCC symbol pattern (e.g. AAPL240119C00150000) infers OPTION kind
    /// and matches against an existing option asset.
    #[tokio::test]
    async fn test_infer_asset_kind_occ_symbol() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());

        let account = create_test_account("acc-1", "USD");
        account_service.add_account(account);

        // Add an option asset matching the OCC symbol
        let asset = create_test_asset_with_instrument(
            "aapl-opt-uuid",
            "AAPL240119C00150000",
            None,
            Some(InstrumentType::Option),
            "USD",
        );
        asset_service.add_asset(asset);

        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        );

        // OCC symbol with no explicit kind input — should be inferred as OPTION
        let new_activity = NewActivity {
            payee: None,
            description: None,
            id: Some("activity-occ-1".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                symbol: Some("AAPL240119C00150000".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(2)),
            unit_price: Some(dec!(5)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(10)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };

        let result = activity_service.create_activity(new_activity).await;
        assert!(result.is_ok(), "Expected Ok, got {:?}", result);

        let created = result.unwrap();
        assert_eq!(
            created.asset_id,
            Some("aapl-opt-uuid".to_string()),
            "OCC symbol should match existing option asset"
        );
    }

    // ── Transfer pair sync ──────────────────────────────────────────────────────

    #[tokio::test]
    async fn test_update_activity_propagates_to_transfer_counterpart() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());
        let quote_service = Arc::new(MockQuoteService);
        account_service.add_account(create_test_account("acc-out", "USD"));
        account_service.add_account(create_test_account("acc-in", "USD"));

        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        )
        .with_event_sink(event_sink.clone());

        let date_original = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let date_updated = DateTime::parse_from_rfc3339("2024-02-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        activity_repository.activities.lock().unwrap().extend([
            Activity {
                description: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset_id: None,
                activity_type: "TRANSFER_OUT".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Draft,
                activity_date: date_original,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(500)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: None,
                source_record_id: None,
                source_group_id: Some("grp-1".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: true,
                created_at: date_original,
                updated_at: date_original,
            },
            Activity {
                description: None,
                id: "transfer-in".to_string(),
                account_id: "acc-in".to_string(),
                asset_id: None,
                activity_type: "TRANSFER_IN".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Draft,
                activity_date: date_original,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(500)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: None,
                source_record_id: None,
                source_group_id: Some("grp-1".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: true,
                created_at: date_original,
                updated_at: date_original,
            },
        ]);

        let update = crate::activities::ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: "transfer-out".to_string(),
            account_id: "acc-out".to_string(),
            asset: None,
            activity_type: "TRANSFER_OUT".to_string(),
            subtype: None,
            activity_date: date_updated.to_rfc3339(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(dec!(750))),
            status: Some(ActivityStatus::Posted),
            needs_review: Some(false),
            notes: Some(Some("moved funds".to_string())),
            fx_rate: None,
            metadata: None,
        };

        activity_service
            .update_activity(update)
            .await
            .expect("update should succeed");

        let stored = activity_repository.activities.lock().unwrap().clone();

        let counterpart = stored
            .iter()
            .find(|a| a.id == "transfer-in")
            .expect("transfer-in should still exist");

        assert_eq!(counterpart.amount, Some(dec!(750)), "amount propagated");
        assert_eq!(counterpart.activity_date, date_updated, "date propagated");
        assert_eq!(
            counterpart.notes,
            Some("moved funds".to_string()),
            "notes propagated"
        );
        assert_eq!(counterpart.account_id, "acc-in", "account_id not changed");
        assert_eq!(
            counterpart.status,
            ActivityStatus::Posted,
            "status propagated"
        );
        assert!(!counterpart.needs_review, "review approval propagated");
        assert_eq!(
            counterpart.activity_type, "TRANSFER_IN",
            "activity_type not changed"
        );
    }

    #[tokio::test]
    async fn update_leaves_other_activities_of_its_source_group_alone() {
        // Broker sync can group rows that are not a linked transfer pair,
        // such as a deposit and its fee: editing one must not copy onto the
        // other.
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "USD"));
        let activity_repository = Arc::new(MockActivityRepository::new());
        let mut deposit = create_stored_activity("deposit-1", "acc-1", None);
        deposit.activity_type = "DEPOSIT".to_string();
        deposit.quantity = None;
        deposit.unit_price = None;
        deposit.source_group_id = Some("broker-group".to_string());
        let mut fee = deposit.clone();
        fee.id = "fee-1".to_string();
        fee.activity_type = "FEE".to_string();
        fee.amount = Some(dec!(5));
        fee.notes = Some("broker fee".to_string());
        fee.activity_date = DateTime::parse_from_rfc3339("2024-01-10T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        activity_repository.add_activity(deposit);
        activity_repository.add_activity(fee);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let stored_fee =
            || serde_json::to_value(activity_repository.get_activity("fee-1").unwrap()).unwrap();
        let fee_before = stored_fee();

        let updated = activity_service
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "deposit-1".to_string(),
                account_id: "acc-1".to_string(),
                asset: None,
                activity_type: "DEPOSIT".to_string(),
                subtype: None,
                activity_date: "2024-02-01T00:00:00Z".to_string(),
                quantity: None,
                unit_price: None,
                currency: "EUR".to_string(),
                fee: None,
                tax: None,
                amount: Some(Some(dec!(150))),
                status: None,
                needs_review: None,
                notes: Some(Some("corrected".to_string())),
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("update");

        assert_eq!(updated.amount, Some(dec!(150)));
        assert_eq!(stored_fee(), fee_before);
    }

    #[tokio::test]
    async fn ordinary_edit_leaves_draft_counterpart_lifecycle_alone() {
        // The grid echoes the primary's current status on every save. An edit
        // that changes nothing about the primary's lifecycle must neither fail
        // on nor mutate a Draft-in-review counterpart.
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-out", "USD"));
        account_service.add_account(create_test_account("acc-in", "USD"));
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.quantity = None;
        transfer_out.unit_price = None;
        transfer_out.amount = Some(dec!(500));
        transfer_out.source_group_id = Some("grp-mixed".to_string());
        transfer_out.activity_date = date;
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut transfer_in = transfer_out.clone();
        transfer_in.id = "transfer-in".to_string();
        transfer_in.account_id = "acc-in".to_string();
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.status = ActivityStatus::Draft;
        transfer_in.needs_review = true;
        activity_repository
            .activities
            .lock()
            .unwrap()
            .extend([transfer_out, transfer_in]);

        activity_service
            .update_activity(crate::activities::ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset: None,
                activity_type: "TRANSFER_OUT".to_string(),
                subtype: None,
                activity_date: date.to_rfc3339(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Some(dec!(600))),
                status: Some(ActivityStatus::Posted),
                needs_review: None,
                notes: Some(Some("just a note".to_string())),
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("editing the posted leg must not trip the counterpart's review guard");

        let stored = activity_repository.activities.lock().unwrap().clone();
        let counterpart = stored
            .iter()
            .find(|a| a.id == "transfer-in")
            .expect("counterpart exists");
        assert_eq!(counterpart.status, ActivityStatus::Draft);
        assert!(counterpart.needs_review);
    }

    #[tokio::test]
    async fn approving_posted_leg_posts_and_clears_draft_counterpart() {
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-out", "USD"));
        account_service.add_account(create_test_account("acc-in", "USD"));
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.quantity = None;
        transfer_out.unit_price = None;
        transfer_out.amount = Some(dec!(500));
        transfer_out.needs_review = true;
        transfer_out.source_group_id = Some("grp-approve".to_string());
        transfer_out.activity_date = date;
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut transfer_in = transfer_out.clone();
        transfer_in.id = "transfer-in".to_string();
        transfer_in.account_id = "acc-in".to_string();
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.status = ActivityStatus::Draft;
        activity_repository
            .activities
            .lock()
            .unwrap()
            .extend([transfer_out, transfer_in]);

        activity_service
            .update_activity(crate::activities::ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset: None,
                activity_type: "TRANSFER_OUT".to_string(),
                subtype: None,
                activity_date: date.to_rfc3339(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Some(dec!(500))),
                status: Some(ActivityStatus::Posted),
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("approving one leg approves the pair");

        let stored = activity_repository.activities.lock().unwrap().clone();
        let counterpart = stored
            .iter()
            .find(|a| a.id == "transfer-in")
            .expect("counterpart exists");
        assert_eq!(counterpart.status, ActivityStatus::Posted);
        assert!(!counterpart.needs_review);
    }

    #[tokio::test]
    async fn voiding_unflagged_leg_clears_flagged_counterpart_review() {
        // A voided activity counts toward nothing, so it leaves the review
        // queue, even when only the counterpart was waiting for review.
        let account_service = Arc::new(MockAccountService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-out", "USD"));
        account_service.add_account(create_test_account("acc-in", "USD"));
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut transfer_out = create_stored_activity("transfer-out", "acc-out", None);
        transfer_out.activity_type = "TRANSFER_OUT".to_string();
        transfer_out.quantity = None;
        transfer_out.unit_price = None;
        transfer_out.amount = Some(dec!(500));
        transfer_out.source_group_id = Some("grp-void".to_string());
        transfer_out.activity_date = date;
        transfer_out.metadata = Some(json!({ "flow": { "is_external": false } }));
        let mut transfer_in = transfer_out.clone();
        transfer_in.id = "transfer-in".to_string();
        transfer_in.account_id = "acc-in".to_string();
        transfer_in.activity_type = "TRANSFER_IN".to_string();
        transfer_in.needs_review = true;
        activity_repository
            .activities
            .lock()
            .unwrap()
            .extend([transfer_out, transfer_in]);

        activity_service
            .update_activity(crate::activities::ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                split_review: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset: None,
                activity_type: "TRANSFER_OUT".to_string(),
                subtype: None,
                activity_date: date.to_rfc3339(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: Some(ActivityStatus::Void),
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("voiding one leg voids the pair");

        let stored = activity_repository.activities.lock().unwrap().clone();
        let counterpart = stored
            .iter()
            .find(|a| a.id == "transfer-in")
            .expect("counterpart exists");
        assert_eq!(counterpart.status, ActivityStatus::Void);
        assert!(!counterpart.needs_review);
    }

    #[tokio::test]
    async fn test_delete_activity_cascades_transfer_pair() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let event_sink = Arc::new(MockDomainEventSink::new());
        let quote_service = Arc::new(MockQuoteService);
        let activity_service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            quote_service,
        )
        .with_event_sink(event_sink.clone());

        let date = DateTime::parse_from_rfc3339("2024-01-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        activity_repository.activities.lock().unwrap().extend([
            Activity {
                description: None,
                id: "transfer-out".to_string(),
                account_id: "acc-out".to_string(),
                asset_id: None,
                activity_type: "TRANSFER_OUT".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: None,
                source_record_id: None,
                source_group_id: Some("grp-cascade".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: date,
                updated_at: date,
            },
            Activity {
                description: None,
                id: "transfer-in".to_string(),
                account_id: "acc-in".to_string(),
                asset_id: None,
                activity_type: "TRANSFER_IN".to_string(),
                activity_type_override: None,
                source_type: None,
                subtype: None,
                status: ActivityStatus::Posted,
                activity_date: date,
                settlement_date: None,
                quantity: None,
                unit_price: None,
                amount: Some(dec!(100)),
                fee: Some(dec!(0)),
                tax: None,
                currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                metadata: Some(json!({ "flow": { "is_external": false } })),
                source_system: None,
                source_record_id: None,
                source_group_id: Some("grp-cascade".to_string()),
                idempotency_key: None,
                import_run_id: None,
                is_user_modified: false,
                needs_review: false,
                created_at: date,
                updated_at: date,
            },
        ]);

        activity_service
            .delete_activity("transfer-out".to_string())
            .await
            .expect("delete should succeed");

        let stored = activity_repository.activities.lock().unwrap().clone();
        assert!(
            stored
                .iter()
                .all(|a| a.source_group_id.as_deref() != Some("grp-cascade")),
            "both transfer legs should be deleted"
        );
        assert_eq!(stored.len(), 0, "no activities should remain");

        // Both accounts must appear in the emitted event
        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DomainEvent::ActivitiesChanged { account_ids, .. } => {
                let mut ids = account_ids.clone();
                ids.sort();
                assert_eq!(ids, vec!["acc-in", "acc-out"]);
            }
            event => panic!("expected ActivitiesChanged, got {event:?}"),
        }
    }

    // ───────────────────────────────────────────────────────────────────
    // Import writer-boundary policy — one test per policy-table behavior,
    // through the REAL entry point (`import_activities`), asserting the
    // persisted amount and review flag. These are the cases the CSV-import
    // bypass shipped without (PR #1571 review).
    // ───────────────────────────────────────────────────────────────────

    fn qa_import_row(account_id: &str, activity_type: &str, currency: &str) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2024-02-01".to_string(),
            symbol: String::new(),
            activity_type: activity_type.to_string(),
            quantity: None,
            unit_price: None,
            currency: currency.to_string(),
            fee: None,
            tax: None,
            amount: None,
            comment: None,
            account_id: Some(account_id.to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    fn qa_import_service(
        account_currency: &str,
        assets: Vec<Asset>,
    ) -> (ActivityService, Arc<MockActivityRepository>, Account) {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let fx_service = Arc::new(MockFxService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        let account = create_test_account("qa-acc", account_currency);
        account_service.add_account(account.clone());
        for asset in assets {
            asset_service.add_asset(asset);
        }
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        );
        (service, activity_repository, account)
    }

    /// The trade-total policy table (module docs in activities_service.rs),
    /// driven through the real import path. Every case is the same MSFT buy —
    /// 10 x $50 with a $5 fee, final cash $505 — and differs only in the total
    /// the file supplied.
    #[tokio::test]
    async fn import_applies_the_trade_total_policy_table() {
        let cases = [
            ("missing total is derived", None, dec!(505), false),
            (
                "exact final total is preserved",
                Some(dec!(505)),
                dec!(505),
                false,
            ),
            (
                "gross total is canonicalized to final",
                Some(dec!(500)),
                dec!(505),
                false,
            ),
            (
                "contradicting total is kept and flagged",
                Some(dec!(999)),
                dec!(999),
                true,
            ),
        ];

        for (case, supplied, expected_amount, expected_review) in cases {
            let asset = create_test_asset_with_instrument(
                "qa-msft",
                "MSFT",
                Some("XNAS"),
                Some(InstrumentType::Equity),
                "USD",
            );
            let (service, repository, _) = qa_import_service("USD", vec![asset]);
            let mut row = qa_import_row("qa-acc", "BUY", "USD");
            row.symbol = "MSFT".to_string();
            row.asset_id = Some("qa-msft".to_string());
            row.quantity = Some(dec!(10));
            row.unit_price = Some(dec!(50));
            row.fee = Some(dec!(5));
            row.amount = supplied;

            let result = service.import_activities(vec![row]).await.expect("import");

            assert!(result.summary.success, "{case}: import must succeed");
            assert_eq!(result.summary.imported, 1, "{case}: one row imported");
            let stored = repository.get_activities().expect("stored");
            assert_eq!(stored.len(), 1, "{case}: one row stored");
            assert_eq!(
                stored[0].amount,
                Some(expected_amount),
                "{case}: stored final cash"
            );
            assert_eq!(
                stored[0].needs_review, expected_review,
                "{case}: review flag"
            );
            assert_eq!(
                stored[0].status,
                ActivityStatus::Posted,
                "{case}: stays posted"
            );
        }
    }

    #[tokio::test]
    async fn import_derives_zero_amount_charge_from_its_charge_column() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let mut row = qa_import_row("qa-acc", "FEE", "USD");
        row.amount = Some(Decimal::ZERO);
        row.fee = Some(dec!(9.99));

        service.import_activities(vec![row]).await.expect("import");

        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].amount, Some(dec!(9.99)));
        assert!(!stored[0].needs_review);
    }

    #[tokio::test]
    async fn import_derives_missing_trade_total_in_activity_currency() {
        // Asset quote currency is valuation metadata. The imported monetary
        // inputs declare CAD and therefore derive a CAD final total.
        let asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        let (service, repository, _) = qa_import_service("CAD", vec![asset]);
        let mut row = qa_import_row("qa-acc", "BUY", "CAD");
        row.symbol = "MSFT".to_string();
        row.asset_id = Some("qa-msft".to_string());
        row.quantity = Some(dec!(10));
        row.unit_price = Some(dec!(50));

        let result = service.import_activities(vec![row]).await.expect("import");

        assert!(result.summary.success);
        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].amount, Some(dec!(500)));
        assert!(!stored[0].needs_review);
        assert_eq!(stored[0].status, ActivityStatus::Posted);
        assert!(!result.activities[0].is_draft);
    }

    #[tokio::test]
    async fn import_preserves_cross_currency_supplied_total_untouched() {
        let asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        let (service, repository, _) = qa_import_service("CAD", vec![asset]);
        let mut row = qa_import_row("qa-acc", "BUY", "CAD");
        row.symbol = "MSFT".to_string();
        row.asset_id = Some("qa-msft".to_string());
        row.quantity = Some(dec!(10));
        row.unit_price = Some(dec!(50));
        row.amount = Some(dec!(700));

        service.import_activities(vec![row]).await.expect("import");

        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].amount, Some(dec!(700)));
        assert!(stored[0].needs_review);
        assert_eq!(stored[0].status, ActivityStatus::Posted);
    }

    #[tokio::test]
    async fn import_converts_cross_quote_gross_total_to_final() {
        let asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        let (service, repository, _) = qa_import_service("CAD", vec![asset]);
        let mut row = qa_import_row("qa-acc", "BUY", "CAD");
        row.symbol = "MSFT".to_string();
        row.asset_id = Some("qa-msft".to_string());
        row.quantity = Some(dec!(10));
        row.unit_price = Some(dec!(50));
        row.fee = Some(dec!(5));
        row.amount = Some(dec!(500));

        service.import_activities(vec![row]).await.expect("import");

        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].amount, Some(dec!(505)));
        assert!(!stored[0].needs_review);
        assert_eq!(stored[0].status, ActivityStatus::Posted);
    }

    #[tokio::test]
    async fn import_resolves_symbol_only_rows_before_persistence() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let mut row = qa_import_row("qa-acc", "BUY", "USD");
        row.symbol = "NEWCO".to_string();
        row.quote_ccy = Some("USD".to_string());
        row.instrument_type = Some("EQUITY".to_string());
        row.quote_mode = Some("MANUAL".to_string());
        row.quantity = Some(dec!(4));
        row.unit_price = Some(dec!(25));
        row.fee = Some(dec!(1));

        let result = service.import_activities(vec![row]).await.expect("import");

        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.assets_created, 1);
        let stored = repository.get_activities().expect("stored");
        assert!(stored[0].asset_id.is_some());
        assert_eq!(stored[0].amount, Some(dec!(101)));
        assert!(!stored[0].needs_review);
    }

    fn qa_msft_buy_row() -> ActivityImport {
        let mut row = qa_import_row("qa-acc", "BUY", "USD");
        row.date = "2024-05-02".to_string();
        row.symbol = "MSFT".to_string();
        row.exchange_mic = Some("XNAS".to_string());
        row.quote_ccy = Some("USD".to_string());
        row.instrument_type = Some("EQUITY".to_string());
        row.quantity = Some(dec!(2));
        row.unit_price = Some(dec!(400));
        row.amount = Some(dec!(800));
        row
    }

    // A symbol-only import keys its row by symbol@mic, and checking the same row
    // once the asset exists keys it by asset ID. Each must find the other.
    #[tokio::test]
    async fn reimport_finds_trade_whose_asset_the_first_import_created() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let row = qa_msft_buy_row();

        let first = service
            .import_activities(vec![row.clone()])
            .await
            .expect("first import");
        assert_eq!(first.summary.imported, 1);
        assert_eq!(first.summary.assets_created, 1);
        let stored_id = repository.get_activities().expect("stored")[0].id.clone();

        let checked = service
            .check_activities_import(vec![row.clone()])
            .await
            .expect("check");
        assert!(checked[0].asset_id.is_some());
        assert_eq!(
            checked[0].duplicate_of_id.as_deref(),
            Some(stored_id.as_str())
        );

        for rows in [checked, vec![row]] {
            let result = service.import_activities(rows).await.expect("re-import");
            assert_eq!(result.summary.imported, 0);
            assert_eq!(result.summary.duplicates, 1);
            assert_eq!(
                result.activities[0].duplicate_of_id.as_deref(),
                Some(stored_id.as_str())
            );
        }
        assert_eq!(repository.get_activities().expect("stored").len(), 1);
    }

    #[tokio::test]
    async fn symbol_only_import_finds_trade_stored_under_its_asset_id() {
        let mut asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        asset.instrument_key = Some("EQUITY:MSFT@XNAS".to_string());
        let (service, repository, _) = qa_import_service("USD", vec![asset]);
        let row = qa_msft_buy_row();
        let mut with_asset_id = row.clone();
        with_asset_id.asset_id = Some("qa-msft".to_string());

        let first = service
            .import_activities(vec![with_asset_id])
            .await
            .expect("first import");
        assert_eq!(first.summary.imported, 1);
        let stored_id = repository.get_activities().expect("stored")[0].id.clone();

        let checked = service
            .check_activities_import(vec![row.clone()])
            .await
            .expect("check");
        assert_eq!(
            checked[0].duplicate_of_id.as_deref(),
            Some(stored_id.as_str())
        );

        let result = service
            .import_activities(vec![row])
            .await
            .expect("re-import");
        assert_eq!(result.summary.imported, 0);
        assert_eq!(result.summary.duplicates, 1);
        assert_eq!(
            result.activities[0].duplicate_of_id.as_deref(),
            Some(stored_id.as_str())
        );
        assert_eq!(repository.get_activities().expect("stored").len(), 1);
    }

    #[tokio::test]
    async fn symbol_key_of_a_trade_in_another_asset_is_not_a_duplicate() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let row = qa_msft_buy_row();
        service
            .import_activities(vec![row.clone()])
            .await
            .expect("first import");
        repository.activities.lock().unwrap()[0].asset_id = Some("qa-other".to_string());

        let checked = service
            .check_activities_import(vec![row])
            .await
            .expect("check");
        assert!(checked[0].asset_id.is_some());
        assert!(checked[0].duplicate_of_id.is_none());

        let result = service.import_activities(checked).await.expect("re-import");
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 0);
    }

    // Edits keep a trade's import key, so re-importing the row it came from is
    // still a duplicate. The other key form must agree with the exact key.
    #[tokio::test]
    async fn edited_trade_stays_a_duplicate_in_both_key_forms() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let row = qa_msft_buy_row();
        service.import_activities(vec![row.clone()]).await.unwrap();
        repository.activities.lock().unwrap()[0].quantity = Some(dec!(3));

        let checked = service
            .check_activities_import(vec![row.clone()])
            .await
            .unwrap();
        assert!(checked[0].duplicate_of_id.is_some());
        for rows in [vec![row], checked] {
            let result = service.import_activities(rows).await.unwrap();
            assert_eq!(result.summary.imported, 0);
            assert_eq!(result.summary.duplicates, 1);
        }
        assert_eq!(repository.get_activities().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn asset_id_row_finds_trade_stored_under_its_symbol_key() {
        for symbol in ["", "MSFT"] {
            let (service, repository, _) = qa_import_service("USD", Vec::new());
            let mut row = qa_msft_buy_row();
            service.import_activities(vec![row.clone()]).await.unwrap();
            row.asset_id = repository.get_activities().unwrap()[0].asset_id.clone();
            row.symbol = symbol.to_string();
            row.exchange_mic = None;
            let checked = service
                .check_activities_import(vec![row.clone()])
                .await
                .unwrap();
            assert!(checked[0].duplicate_of_id.is_some());
            for rows in [vec![row], checked] {
                let result = service.import_activities(rows).await.unwrap();
                assert_eq!(result.summary.imported, 0, "{symbol:?}");
                assert_eq!(result.summary.duplicates, 1, "{symbol:?}");
            }
            assert_eq!(repository.get_activities().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn reimport_finds_trade_with_derived_gross_or_minor_unit_total() {
        for amount in [None, Some(dec!(800)), Some(dec!(803))] {
            for currency in ["USD", "GBp"] {
                let (service, repository, _) = qa_import_service("USD", Vec::new());
                let mut row = qa_msft_buy_row();
                row.currency = currency.to_string();
                row.amount = amount;
                row.fee = Some(dec!(2));
                row.tax = Some(dec!(1));
                service.import_activities(vec![row.clone()]).await.unwrap();
                let checked = service.check_activities_import(vec![row]).await.unwrap();
                assert!(
                    checked[0].duplicate_of_id.is_some(),
                    "{amount:?} {currency}"
                );
                let result = service.import_activities(checked).await.unwrap();
                assert_eq!(result.summary.imported, 0, "{amount:?} {currency}");
                assert_eq!(result.summary.duplicates, 1, "{amount:?} {currency}");
                assert_eq!(repository.get_activities().unwrap().len(), 1);
            }
        }
    }

    #[tokio::test]
    async fn force_import_overrides_an_other_form_duplicate() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let mut row = qa_msft_buy_row();
        service.import_activities(vec![row.clone()]).await.unwrap();
        row.asset_id = repository.get_activities().unwrap()[0].asset_id.clone();
        let mut forced = row.clone();
        forced.force_import = true;
        let mut fresh = row.clone();
        fresh.date = "2024-05-03".to_string();
        let result = service
            .import_activities(vec![row, forced, fresh.clone(), fresh])
            .await
            .unwrap();
        assert_eq!(result.summary.imported, 2);
        assert_eq!(result.summary.duplicates, 2);
        let stored = repository.get_activities().unwrap();
        assert_eq!(stored.len(), 3);
        assert_eq!(
            stored
                .iter()
                .filter(|row| row.idempotency_key.is_none())
                .count(),
            1
        );
    }

    fn qa_msft_buy_row_with_source_id(source_record_id: &str) -> ActivityImport {
        let mut row = qa_msft_buy_row();
        row.source_record_id = Some(source_record_id.to_string());
        row
    }

    fn rename_stored_activities(repository: &MockActivityRepository, ids: &[&str]) {
        let mut stored = repository.activities.lock().unwrap();
        assert_eq!(stored.len(), ids.len());
        for (activity, id) in stored.iter_mut().zip(ids) {
            activity.id = id.to_string();
        }
    }

    // Two transactions with the same values import as two activities when
    // their source gives them different IDs, and a later import of each
    // matches it by ID, even with other values or comment.
    #[tokio::test]
    async fn rows_with_source_record_ids_match_by_id_not_values() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let mut rows = vec![
            qa_msft_buy_row_with_source_id("folio-1/7"),
            qa_msft_buy_row_with_source_id("folio-2/7"),
        ];
        rows[1].line_number = Some(2);

        let checked = service.check_activities_import(rows.clone()).await.unwrap();
        assert!(checked
            .iter()
            .all(|row| row.duplicate_of_id.is_none() && row.duplicate_of_line_number.is_none()));
        let first = service.import_activities(rows.clone()).await.unwrap();
        assert_eq!(first.summary.imported, 2);
        rename_stored_activities(&repository, &["stored-1", "stored-2"]);
        let stored = repository.get_activities().unwrap();
        assert_eq!(stored[0].source_record_id.as_deref(), Some("folio-1/7"));
        assert_eq!(stored[1].source_record_id.as_deref(), Some("folio-2/7"));
        assert!(stored
            .iter()
            .all(|activity| activity.source_system.as_deref() == Some("CSV")));

        let mut again = vec![rows[1].clone(), rows[0].clone()];
        again[0].source_record_id = Some(" folio-2/7 ".to_string());
        again[1].comment = Some("Reworded".to_string());
        again[1].quantity = Some(dec!(3));
        again[1].amount = Some(dec!(1200));
        let checked = service
            .check_activities_import(again.clone())
            .await
            .unwrap();
        assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("stored-2"));
        assert_eq!(checked[1].duplicate_of_id.as_deref(), Some("stored-1"));
        for rows in [again, checked] {
            let result = service.import_activities(rows).await.unwrap();
            assert_eq!(result.summary.imported, 0);
            assert_eq!(result.summary.duplicates, 2);
        }
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_repeated_source_record_id_is_a_duplicate_within_the_batch() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let first = qa_msft_buy_row_with_source_id("r-1");
        let mut repeat = qa_msft_buy_row_with_source_id("r-1");
        repeat.line_number = Some(2);
        repeat.date = "2024-05-03".to_string();

        let checked = service
            .check_activities_import(vec![first.clone(), repeat.clone()])
            .await
            .unwrap();
        assert!(checked[0].duplicate_of_line_number.is_none());
        assert_eq!(checked[1].duplicate_of_line_number, Some(1));
        let result = service
            .import_activities(vec![first, repeat])
            .await
            .unwrap();
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 1);
        assert_eq!(repository.get_activities().unwrap().len(), 1);
    }

    // An activity imported before its source sent IDs has none and is keyed
    // by its values. The same row with an ID finds it by those values, also
    // under the other asset key form; a forced copy keeps its ID's key and is
    // found by it from then on.
    #[tokio::test]
    async fn a_row_with_a_source_record_id_finds_its_import_without_one() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        service
            .import_activities(vec![qa_msft_buy_row()])
            .await
            .unwrap();
        rename_stored_activities(&repository, &["imported-without-id"]);

        let row = qa_msft_buy_row_with_source_id("r-1");
        let checked = service
            .check_activities_import(vec![row.clone()])
            .await
            .unwrap();
        assert!(checked[0].asset_id.is_some());
        assert_eq!(
            checked[0].duplicate_of_id.as_deref(),
            Some("imported-without-id")
        );
        for rows in [vec![row.clone()], checked.clone()] {
            let result = service.import_activities(rows).await.unwrap();
            assert_eq!(result.summary.imported, 0);
            assert_eq!(result.summary.duplicates, 1);
            assert_eq!(
                result.activities[0].duplicate_of_id.as_deref(),
                Some("imported-without-id")
            );
        }

        let mut forced = checked[0].clone();
        forced.force_import = true;
        let result = service.import_activities(vec![forced]).await.unwrap();
        assert_eq!(result.summary.imported, 1);
        rename_stored_activities(&repository, &["imported-without-id", "forced"]);
        let checked = service.check_activities_import(vec![row]).await.unwrap();
        assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("forced"));
    }

    #[tokio::test]
    async fn forced_source_record_copies_keep_only_a_free_key() {
        for first_forced in [false, true] {
            for same_values in [false, true] {
                let (service, repository, _) = qa_import_service("USD", Vec::new());
                service
                    .import_activities(vec![qa_msft_buy_row()])
                    .await
                    .unwrap();
                rename_stored_activities(&repository, &["legacy"]);

                let mut first = qa_msft_buy_row_with_source_id("r-1");
                first.force_import = first_forced;
                let mut forced = first.clone();
                forced.force_import = true;
                forced.line_number = Some(2);
                if !same_values {
                    forced.comment = Some("Reworded".to_string());
                }
                let mut another_forced = forced.clone();
                another_forced.line_number = Some(3);
                let checked = service
                    .check_activities_import(vec![first, forced, another_forced])
                    .await
                    .unwrap();
                let result = service.import_activities(checked).await.unwrap();
                assert_eq!(result.summary.imported, if first_forced { 3 } else { 2 });
                let stored = repository.get_activities().unwrap();
                let key = crate::activities::compute_source_record_idempotency_key("qa-acc", "r-1");
                assert_eq!(
                    stored
                        .iter()
                        .filter(|row| row.idempotency_key.as_deref() == Some(&key))
                        .count(),
                    1,
                    "first_forced={first_forced}, same_values={same_values}"
                );
                assert_eq!(stored[1].idempotency_key.as_deref(), Some(key.as_str()));

                let mut again = qa_msft_buy_row_with_source_id("r-1");
                again.comment = Some("Changed again".to_string());
                let result = service
                    .import_activities(vec![again.clone()])
                    .await
                    .unwrap();
                assert_eq!(result.summary.imported, 0);
                assert_eq!(result.summary.duplicates, 1);

                again.force_import = true;
                let result = service
                    .import_activities(vec![again.clone(), again])
                    .await
                    .unwrap();
                assert_eq!(result.summary.imported, 2);
                let stored = repository.get_activities().unwrap();
                assert!(stored[stored.len() - 2..]
                    .iter()
                    .all(|row| row.idempotency_key.is_none()));
            }
        }
    }

    #[tokio::test]
    async fn symbol_only_rows_for_different_assets_keep_their_own_matches() {
        let assets = ["USD", "EUR"]
            .into_iter()
            .map(|currency| {
                let mut asset = create_test_asset_with_instrument(
                    &format!("btc-{currency}"),
                    "BTC",
                    None,
                    Some(InstrumentType::Crypto),
                    currency,
                );
                asset.instrument_key = Some(format!("CRYPTO:BTC/{currency}"));
                asset
            })
            .collect();
        let (service, repository, _) = qa_import_service("USD", assets);
        let mut usd = qa_msft_buy_row();
        usd.symbol = "BTC".to_string();
        usd.exchange_mic = None;
        usd.instrument_type = Some("CRYPTO".to_string());
        let mut eur = usd.clone();
        eur.quote_ccy = Some("EUR".to_string());
        let mut stored = eur.clone();
        stored.asset_id = Some("btc-EUR".to_string());
        service.import_activities(vec![stored]).await.unwrap();

        let result = service.import_activities(vec![usd, eur]).await.unwrap();
        assert_eq!(result.summary.imported, 1);
        assert_eq!(result.summary.duplicates, 1);
        assert!(repository
            .get_activities()
            .unwrap()
            .iter()
            .any(|row| row.asset_id.as_deref() == Some("btc-USD")));
    }

    #[tokio::test]
    async fn import_allows_security_transfer_without_amount() {
        let asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        let (service, repository, _) = qa_import_service("USD", vec![asset]);
        let mut row = qa_import_row("qa-acc", "TRANSFER_IN", "USD");
        row.symbol = "MSFT".to_string();
        row.asset_id = Some("qa-msft".to_string());
        row.quantity = Some(dec!(3));
        row.unit_price = Some(dec!(90));

        let result = service.import_activities(vec![row]).await.expect("import");

        assert_eq!(result.summary.imported, 1);
        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].amount, None);
        assert!(!stored[0].needs_review);
        assert_eq!(stored[0].status, ActivityStatus::Posted);
    }

    #[tokio::test]
    async fn import_books_the_expected_ledger_effect() {
        // The ledger test the review demanded: import a mixed batch and
        // assert the resulting CASH, not row counts. Every stored row is
        // resolved through the runtime resolver (final-only), so this fails
        // if any writer stores a silent-zero or a gross total.
        let asset = create_test_asset_with_instrument(
            "qa-msft",
            "MSFT",
            Some("XNAS"),
            Some(InstrumentType::Equity),
            "USD",
        );
        let (service, repository, _) = qa_import_service("USD", vec![asset]);

        let mut buy = qa_import_row("qa-acc", "BUY", "USD");
        buy.symbol = "MSFT".to_string();
        buy.asset_id = Some("qa-msft".to_string());
        buy.quantity = Some(dec!(10));
        buy.unit_price = Some(dec!(50));
        buy.fee = Some(dec!(5));
        buy.line_number = Some(1);

        let mut sell = qa_import_row("qa-acc", "SELL", "USD");
        sell.date = "2024-02-02".to_string();
        sell.symbol = "MSFT".to_string();
        sell.asset_id = Some("qa-msft".to_string());
        sell.quantity = Some(dec!(5));
        sell.unit_price = Some(dec!(60));
        sell.fee = Some(dec!(3));
        sell.tax = Some(dec!(1));
        sell.line_number = Some(2);

        let mut deposit = qa_import_row("qa-acc", "DEPOSIT", "USD");
        deposit.date = "2024-02-03".to_string();
        deposit.amount = Some(dec!(1000));
        deposit.line_number = Some(3);

        let mut fee = qa_import_row("qa-acc", "FEE", "USD");
        fee.date = "2024-02-04".to_string();
        fee.amount = Some(Decimal::ZERO);
        fee.fee = Some(dec!(9.99));
        fee.line_number = Some(4);

        let result = service
            .import_activities(vec![buy, sell, deposit, fee])
            .await
            .expect("import");
        assert_eq!(result.summary.imported, 4);

        let stored = repository.get_activities().expect("stored");
        let booked: Decimal = stored
            .iter()
            .map(|activity| {
                crate::portfolio::economic_events::ActivityEconomicsResolver::resolve_cash(
                    activity,
                    Decimal::ONE,
                )
                .signed_cash_effect
                .unwrap_or(Decimal::ZERO)
            })
            .sum();
        // 1000 - 505 + 296 - 9.99
        assert_eq!(booked, dec!(781.01));
    }

    fn seed_internal_cash_transfer_pair(
        activity_repository: &MockActivityRepository,
        group_id: &str,
    ) {
        for (id, account_id, activity_type) in [
            ("pair-out", "acc-a", "TRANSFER_OUT"),
            ("pair-in", "acc-b", "TRANSFER_IN"),
        ] {
            let mut activity = create_cash_transfer_activity(
                id,
                account_id,
                activity_type,
                "2024-01-17T00:00:00Z",
                dec!(100),
                "USD",
            );
            activity.source_group_id = Some(group_id.to_string());
            activity.metadata = Some(json!({ "flow": { "is_external": false } }));
            activity_repository.add_activity(activity);
        }
    }

    fn build_transfer_pair_service(
        activity_repository: Arc<MockActivityRepository>,
    ) -> ActivityService {
        ActivityService::new(
            activity_repository,
            Arc::new(MockAccountService::new()),
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    #[tokio::test]
    async fn test_get_transfer_pair_returns_pair_for_linked_activity() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        seed_internal_cash_transfer_pair(&activity_repository, "group-internal");
        let activity_service = build_transfer_pair_service(activity_repository);

        let pair = activity_service
            .get_transfer_pair_for_activity("pair-in".to_string())
            .expect("lookup should succeed")
            .expect("linked activity should resolve to a pair");

        assert_eq!(pair.transfer_out.id, "pair-out");
        assert_eq!(pair.transfer_in.id, "pair-in");
    }

    #[tokio::test]
    async fn test_get_transfer_pair_returns_none_for_unpaired_activity() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.add_activity(create_cash_transfer_activity(
            "lonely-out",
            "acc-a",
            "TRANSFER_OUT",
            "2024-01-17T00:00:00Z",
            dec!(100),
            "USD",
        ));
        let activity_service = build_transfer_pair_service(activity_repository);

        let pair = activity_service
            .get_transfer_pair_for_activity("lonely-out".to_string())
            .expect("unpaired activity should not be an error");

        assert!(pair.is_none());
    }

    #[tokio::test]
    async fn test_get_transfer_pair_returns_none_for_grouped_external_transfer() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        for (id, account_id, activity_type) in [
            ("external-out", "acc-a", "TRANSFER_OUT"),
            ("external-in", "acc-b", "TRANSFER_IN"),
        ] {
            let mut activity = create_cash_transfer_activity(
                id,
                account_id,
                activity_type,
                "2024-01-17T00:00:00Z",
                dec!(100),
                "USD",
            );
            activity.source_group_id = Some("group-external".to_string());
            activity_repository.add_activity(activity);
        }
        let activity_service = build_transfer_pair_service(activity_repository);

        let pair = activity_service
            .get_transfer_pair_for_activity("external-in".to_string())
            .expect("external pair should not be an error");

        assert!(pair.is_none());
    }

    #[tokio::test]
    async fn test_get_transfer_pair_errors_for_unknown_activity() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        let activity_service = build_transfer_pair_service(activity_repository);

        let result = activity_service.get_transfer_pair_for_activity("missing".to_string());

        assert!(result.is_err());
    }

    // ───────────────────────────────────────────────────────────────────
    // Bare activity dates (#1701). A bare `YYYY-MM-DD` is a calendar day and
    // is stored on that day in the configured timezone: UTC midnight, where it
    // used to land, falls on the previous day west of UTC.
    // ───────────────────────────────────────────────────────────────────

    fn bank_account() -> Account {
        let mut bank = create_test_account("bank-1", "USD");
        bank.account_type = "CASH".to_string();
        bank
    }

    fn dated_service(timezone: &str) -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(bank_account());
        ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
        .with_timezone(Arc::new(std::sync::RwLock::new(timezone.to_string())))
    }

    fn dated_deposit(activity_date: &str) -> NewActivity {
        let mut deposit = create_test_cash_create("deposit", "bank-1", "DEPOSIT", "USD");
        deposit.activity_date = activity_date.to_string();
        deposit
    }

    fn instant(timestamp: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(timestamp)
            .unwrap()
            .with_timezone(&Utc)
    }

    /// The in-app assistant's batch confirm sends each draft's bare date to the
    /// bulk path. With Toronto configured it was stored at UTC midnight, which
    /// shows there as the day before.
    #[tokio::test]
    async fn bulk_create_stores_a_bare_date_on_its_day_in_the_configured_timezone() {
        let result = dated_service("America/Toronto")
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![dated_deposit("2026-04-01")],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .expect("bulk create");
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.created[0].activity_date,
            instant("2026-04-01T04:00:00Z")
        );
    }

    #[tokio::test]
    async fn activity_dates_keep_timestamps_and_place_bare_dates_by_timezone() {
        for (timezone, submitted, stored) in [
            // Timestamps keep their instant, including the CSV wizard's
            // browser-local midnight.
            (
                "America/Toronto",
                "2026-04-01T09:30:00-04:00",
                "2026-04-01T13:30:00Z",
            ),
            (
                "America/Toronto",
                "2026-04-01T04:00:00.000Z",
                "2026-04-01T04:00:00Z",
            ),
            (
                "Europe/Paris",
                "2026-03-31T22:00:00.000Z",
                "2026-03-31T22:00:00Z",
            ),
            // West of UTC a bare date is stored at local midnight.
            ("America/Toronto", "2026-04-01", "2026-04-01T04:00:00Z"),
            ("Pacific/Honolulu", "2026-04-01", "2026-04-01T10:00:00Z"),
            // At or east of UTC, or with no timezone, at UTC midnight as before.
            ("Europe/Paris", "2026-04-01", "2026-04-01T00:00:00Z"),
            ("UTC", "2026-04-01", "2026-04-01T00:00:00Z"),
            ("", "2026-04-01", "2026-04-01T00:00:00Z"),
            // Surrounding whitespace is ignored whatever the timezone.
            ("America/Toronto", " 2026-04-01\n", "2026-04-01T04:00:00Z"),
            ("Europe/Paris", " 2026-04-01 ", "2026-04-01T00:00:00Z"),
            ("", "2026-04-01\n", "2026-04-01T00:00:00Z"),
            // Chile skips midnight on 2024-09-08: the day starts at 01:00 -03:00.
            ("America/Santiago", "2024-09-08", "2024-09-08T04:00:00Z"),
        ] {
            let created = dated_service(timezone)
                .create_activity(dated_deposit(submitted))
                .await
                .unwrap_or_else(|error| panic!("{timezone} {submitted:?}: {error}"));
            assert_eq!(
                created.activity_date,
                instant(stored),
                "{timezone} {submitted:?}"
            );
        }
    }

    /// Day-precision broker feeds (bare YYYY-MM-DD or exact UTC midnight such
    /// as Schwab's `T00:00:00Z`) land on the broker's calendar day in the
    /// configured timezone, while real intraday timestamps and non-UTC offsets
    /// keep their exact instant.
    #[tokio::test]
    async fn sync_places_date_only_broker_dates_on_their_day_and_keeps_intraday_timestamps() {
        for (timezone, received, expected) in [
            // Bare calendar dates west of UTC move to local midnight.
            ("America/Toronto", "2026-04-01", "2026-04-01T00:00:00-04:00"),
            // Schwab-style UTC midnight timestamps west of UTC (DST and standard time).
            (
                "America/New_York",
                "2026-07-15T00:00:00Z",
                "2026-07-15T00:00:00-04:00",
            ),
            (
                "America/New_York",
                "2026-11-25T00:00:00Z",
                "2026-11-25T00:00:00-05:00",
            ),
            (
                "America/New_York",
                "2026-11-25T00:00:00+00:00",
                "2026-11-25T00:00:00-05:00",
            ),
            (
                "America/Los_Angeles",
                "2026-11-25T00:00:00Z",
                "2026-11-25T00:00:00-08:00",
            ),
            (
                "America/New_York",
                "2026-11-25T00:00:00.000Z",
                "2026-11-25T00:00:00-05:00",
            ),
            // DST spring-forward skipping midnight, extreme west/east offsets,
            // and minimum supported date boundary.
            (
                "America/Santiago",
                "2024-09-08T00:00:00Z",
                "2024-09-08T01:00:00-03:00",
            ),
            (
                "Pacific/Honolulu",
                "2026-11-25T00:00:00Z",
                "2026-11-25T00:00:00-10:00",
            ),
            (
                "Pacific/Kiritimati",
                "2026-11-25T00:00:00Z",
                "2026-11-25T00:00:00Z",
            ),
            (
                "America/New_York",
                "1970-01-01T00:00:00Z",
                "1970-01-01T00:00:00-05:00",
            ),
            (
                "UTC",
                "1969-12-31T23:30:00-01:00",
                "1970-01-01T00:30:00+00:00",
            ),
            // At or east of UTC, UTC midnight already falls on the same calendar day.
            ("UTC", "2026-11-25T00:00:00Z", "2026-11-25T00:00:00Z"),
            (
                "Europe/Paris",
                "2026-11-25T00:00:00Z",
                "2026-11-25T00:00:00Z",
            ),
            ("UTC", "2026-04-01", "2026-04-01"),
            // Real intraday timestamps, broker-local midnights, subsecond timestamps,
            // and explicit non-UTC offsets keep their exact instant.
            (
                "America/New_York",
                "2026-11-25T05:00:00Z",
                "2026-11-25T05:00:00Z",
            ),
            (
                "America/New_York",
                "2026-11-25T14:32:10Z",
                "2026-11-25T14:32:10Z",
            ),
            (
                "America/New_York",
                "2026-11-25T00:00:00.123Z",
                "2026-11-25T00:00:00.123Z",
            ),
            (
                "America/New_York",
                "2026-11-25T00:00:00-05:00",
                "2026-11-25T00:00:00-05:00",
            ),
        ] {
            let result = dated_service(timezone)
                .prepare_activities_for_sync(vec![dated_deposit(received)], &bank_account())
                .await
                .unwrap_or_else(|error| panic!("{timezone} {received:?}: {error}"));
            assert!(
                result.errors.is_empty(),
                "{timezone} {received:?}: {:?}",
                result.errors
            );
            assert_eq!(
                result.prepared[0].activity.activity_date, expected,
                "{timezone} {received:?}"
            );
            assert_ne!(
                result.prepared[0].activity.needs_review,
                Some(true),
                "{timezone} {received:?} must not be held for review"
            );
        }
    }

    /// Manual entries with an explicit UTC midnight timestamp (e.g. a user in
    /// Eastern Time selecting 7:00 PM EST / 8:00 PM EDT) keep their instant.
    #[tokio::test]
    async fn manual_create_keeps_explicit_utc_midnight_timestamp() {
        let created = dated_service("America/New_York")
            .create_activity(dated_deposit("2026-11-25T00:00:00Z"))
            .await
            .expect("manual create");
        assert_eq!(created.activity_date, instant("2026-11-25T00:00:00Z"));
    }

    /// 24/7 crypto accounts can execute legitimately at 00:00:00Z (e.g.
    /// scheduled recurring buys), so sync keeps explicit UTC midnight instants
    /// on crypto accounts while still normalizing bare YYYY-MM-DD dates.
    #[tokio::test]
    async fn sync_keeps_utc_midnight_on_crypto_accounts_but_normalizes_bare_dates() {
        let mut crypto_account = bank_account();
        crypto_account.account_type = crate::accounts::account_types::CRYPTOCURRENCY.to_string();

        let service = dated_service("America/New_York");
        let utc_midnight = service
            .prepare_activities_for_sync(
                vec![dated_deposit("2026-11-25T00:00:00Z")],
                &crypto_account,
            )
            .await
            .expect("crypto sync");
        assert!(utc_midnight.errors.is_empty());
        assert_eq!(
            utc_midnight.prepared[0].activity.activity_date,
            "2026-11-25T00:00:00Z"
        );

        let bare_date = service
            .prepare_activities_for_sync(vec![dated_deposit("2026-11-25")], &crypto_account)
            .await
            .expect("crypto bare date sync");
        assert!(bare_date.errors.is_empty());
        assert_eq!(
            bare_date.prepared[0].activity.activity_date,
            "2026-11-25T00:00:00-05:00"
        );
    }

    /// An ID-only synced row referencing an existing crypto asset inside a
    /// non-crypto (SECURITIES) account omits `instrument_type` on the input,
    /// so crypto detection must consult the resolved asset after `ensure_assets`.
    #[tokio::test]
    async fn sync_keeps_utc_midnight_for_id_only_crypto_asset_in_securities_account() {
        let mut securities_account = bank_account();
        securities_account.id = "sec-1".to_string();
        securities_account.account_type = crate::accounts::account_types::SECURITIES.to_string();

        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(securities_account.clone());

        let asset_service = Arc::new(MockAssetService::new());
        let mut btc = create_test_asset("btc-asset-id", "USD");
        btc.instrument_type = Some(InstrumentType::Crypto);
        btc.instrument_symbol = Some("BTC".to_string());
        asset_service.assets.lock().unwrap().push(btc);

        let service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
        .with_timezone(Arc::new(std::sync::RwLock::new(
            "America/New_York".to_string(),
        )));

        let mut activity = create_test_cash_create("btc-buy", "sec-1", "BUY", "USD");
        activity.activity_date = "2026-11-25T00:00:00Z".to_string();
        activity.asset = Some(AssetResolutionInput {
            id: Some("btc-asset-id".to_string()),
            ..Default::default()
        });
        activity.quantity = Some(dec!(0.5));
        activity.unit_price = Some(dec!(90000));
        activity.amount = Some(dec!(45000));

        let prepared = service
            .prepare_activities_for_sync(vec![activity], &securities_account)
            .await
            .expect("id-only crypto sync");
        assert!(prepared.errors.is_empty(), "{:?}", prepared.errors);
        assert_eq!(
            prepared.prepared[0].activity.activity_date,
            "2026-11-25T00:00:00Z"
        );
    }

    #[tokio::test]
    async fn import_stores_a_bare_date_on_its_day_in_the_configured_timezone() {
        let (service, repository, account) = qa_import_service("USD", Vec::new());
        let service = service.with_timezone(Arc::new(std::sync::RwLock::new(
            "America/Toronto".to_string(),
        )));
        let mut row = qa_import_row(&account.id, "DEPOSIT", "USD");
        row.date = "2026-04-01".to_string();
        row.amount = Some(dec!(100));
        let result = service.import_activities(vec![row]).await.expect("import");
        assert_eq!(result.summary.imported, 1, "{:?}", result.summary);
        let stored = repository.get_activities().expect("stored");
        assert_eq!(stored[0].activity_date, instant("2026-04-01T04:00:00Z"));
    }

    /// The import check flags a date the import would reject, so a preview and
    /// the import agree, and keeps a bare day as submitted.
    #[tokio::test]
    async fn import_check_flags_unreadable_dates_and_keeps_bare_days() {
        let (service, _, account) = qa_import_service("USD", Vec::new());
        let service = service.with_timezone(Arc::new(std::sync::RwLock::new(
            "America/Toronto".to_string(),
        )));
        let mut readable = qa_import_row(&account.id, "DEPOSIT", "USD");
        readable.date = " 2026-04-01 ".to_string();
        readable.amount = Some(dec!(100));
        let mut unreadable = readable.clone();
        unreadable.date = "07/28/2026".to_string();
        unreadable.line_number = Some(2);

        let checked = service
            .check_activities_import(vec![readable, unreadable])
            .await
            .expect("check");
        assert!(checked[0].is_valid, "{:?}", checked[0].errors);
        assert_eq!(checked[0].date, "2026-04-01");
        assert!(!checked[1].is_valid);
        assert!(
            checked[1]
                .errors
                .as_ref()
                .is_some_and(|errors| errors.contains_key("activityDate")),
            "{:?}",
            checked[1].errors
        );
    }

    // ───────────────────────────────────────────────────────────────────
    // preview_activity_update
    // ───────────────────────────────────────────────────────────────────

    fn stored_snapshot(activity_repository: &MockActivityRepository) -> serde_json::Value {
        serde_json::to_value(&*activity_repository.activities.lock().unwrap()).unwrap()
    }

    fn preview_test_service(
        activity_repository: Arc<MockActivityRepository>,
        fx_service: Arc<MockFxService>,
    ) -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        for (id, account_type) in [
            ("acc-1", "SECURITIES"),
            ("acc-a", "SECURITIES"),
            ("acc-b", "SECURITIES"),
            ("acc-card", crate::accounts::account_types::CREDIT_CARD),
        ] {
            let mut account = create_test_account(id, "USD");
            account.account_type = account_type.to_string();
            account_service.add_account(account);
        }
        let asset_service = Arc::new(MockAssetService::new());
        asset_service.add_asset(create_test_asset("NESN", "USD"));
        ActivityService::new(
            activity_repository,
            account_service,
            asset_service,
            fx_service,
            Arc::new(MockQuoteService),
        )
    }

    fn utc(timestamp: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(timestamp)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[tokio::test]
    async fn preview_activity_update_writes_nothing_that_the_update_writes() {
        // An EUR edit on a USD account: the update registers EUR/USD, the
        // preview only reports what would be stored.
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.add_activity(create_stored_activity("buy-1", "acc-1", Some("NESN")));
        let fx_service = Arc::new(MockFxService::new());
        let activity_service =
            preview_test_service(activity_repository.clone(), fx_service.clone());
        let before = stored_snapshot(&activity_repository);

        let mut update = create_test_activity_update("buy-1", "acc-1", None, "EUR");
        update.fee = Some(Some(dec!(-2.5)));
        let preview = activity_service
            .preview_activity_update(update.clone())
            .expect("preview");

        let previewed = &preview.activity;
        assert_eq!(previewed.existing.id, "buy-1");
        assert_eq!(previewed.update.currency, "EUR");
        assert_eq!(
            previewed.update.fee,
            Some(Some(dec!(2.5))),
            "stored unsigned"
        );
        assert_eq!(
            previewed
                .update
                .asset
                .as_ref()
                .and_then(|asset| asset.id.as_deref()),
            Some("NESN"),
            "an omitted asset keeps the stored one"
        );
        assert_eq!(previewed.activity_date, utc("2024-01-15T00:00:00Z"));
        assert!(preview.linked.is_none());
        assert_eq!(stored_snapshot(&activity_repository), before);
        assert!(fx_service.get_registered_pairs().is_empty());

        activity_service
            .update_activity(update)
            .await
            .expect("update");
        assert!(fx_service
            .get_registered_pairs()
            .contains(&("EUR".to_string(), "USD".to_string())));
        assert_ne!(stored_snapshot(&activity_repository), before);
    }

    #[tokio::test]
    async fn preview_activity_update_places_a_bare_date_on_the_local_day() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.add_activity(create_stored_activity("buy-1", "acc-1", Some("NESN")));
        let activity_service =
            preview_test_service(activity_repository, Arc::new(MockFxService::new()))
                .with_timezone(Arc::new(std::sync::RwLock::new(
                    "America/Toronto".to_string(),
                )));

        let mut update = create_test_activity_update("buy-1", "acc-1", None, "USD");
        update.activity_date = "2024-01-15".to_string();
        let preview = activity_service
            .preview_activity_update(update)
            .expect("preview");

        // Midnight in Toronto (EST) is 05:00 UTC.
        assert_eq!(preview.activity.activity_date, utc("2024-01-15T05:00:00Z"));
    }

    fn seed_sourced_cash_transfer_pair(repository: &MockActivityRepository) {
        seed_internal_cash_transfer_pair(repository, "wf-transfer-provider-pair");
        for row in repository.activities.lock().unwrap().iter_mut() {
            let (date, record) = if row.id == "pair-out" {
                ("2026-01-18T00:00:00Z", "TRN-test-1")
            } else {
                ("2026-01-15T00:00:00Z", "TRN-test-2")
            };
            row.activity_date = utc(date);
            row.notes = Some(format!("Payment · {record}"));
            row.source_system = Some("SIMPLEFIN".into());
            row.source_record_id = Some(record.into());
            row.idempotency_key = Some(format!("key-{record}"));
            row.amount = Some(dec!(100.00));
            row.needs_review = true;
        }
    }

    #[tokio::test]
    async fn sourced_transfer_counterpart_patch_preserves_a_newer_note() {
        for primary_id in ["pair-out", "pair-in"] {
            let repository = Arc::new(MockActivityRepository::new());
            seed_sourced_cash_transfer_pair(&repository);
            let service = preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
            let primary = repository.get_activity(primary_id).unwrap();
            let mut update = create_test_activity_update(
                primary_id,
                &primary.account_id,
                None,
                &primary.currency,
            );
            update.activity_type = primary.activity_type.clone();
            update.activity_date = primary.activity_date.to_rfc3339();
            update.quantity = None;
            update.unit_price = None;
            update.notes = Some(Some("Edited note".into()));
            update.amount = Some(Some(dec!(125)));
            let preview = service.preview_activity_update(update.clone()).unwrap();
            assert_eq!(preview.activity.update.notes, update.notes);
            let counterpart_patch = preview.linked.unwrap().update;
            assert!(
                serde_json::to_value(&counterpart_patch)
                    .unwrap()
                    .get("notes")
                    .is_none(),
                "the untouched imported leg must omit notes"
            );

            // Another edit lands after the service has built the counterpart patch.
            let mut newer_edit = counterpart_patch.clone();
            newer_edit.notes = Some(Some("Newer note".into()));
            repository.update_activity(newer_edit).await.unwrap();
            let saved = repository.update_activity(counterpart_patch).await.unwrap();
            assert_eq!(saved.notes.as_deref(), Some("Newer note"));
            assert_eq!(saved.amount, Some(dec!(125)));
        }
    }

    #[tokio::test]
    async fn sourced_transfer_leg_edits_preserve_counterpart_details_in_preview_and_commit() {
        for bulk in [false, true] {
            for primary_id in ["pair-out", "pair-in"] {
                let repository = Arc::new(MockActivityRepository::new());
                seed_sourced_cash_transfer_pair(&repository);
                let service =
                    preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
                let primary = repository.get_activity(primary_id).unwrap();
                let counterpart_id = if primary_id == "pair-out" {
                    "pair-in"
                } else {
                    "pair-out"
                };
                let counterpart = repository.get_activity(counterpart_id).unwrap();
                // A grid save echoes the edited leg's date and notes, even
                // when the deliberate changes are amount and approval only.
                let mut update = ActivityUpdate {
                    description: None,
                    unlink_transfer_pair_id: None,
                    split_review: None,
                    id: primary.id.clone(),
                    account_id: primary.account_id.clone(),
                    asset: None,
                    activity_type: primary.activity_type.clone(),
                    subtype: None,
                    activity_date: primary.activity_date.to_rfc3339(),
                    quantity: None,
                    unit_price: None,
                    currency: primary.currency.clone(),
                    fee: None,
                    tax: None,
                    amount: Some(Some(dec!(125))),
                    status: None,
                    needs_review: Some(false),
                    notes: None,
                    fx_rate: None,
                    metadata: None,
                };
                // Explicit date/note corrections also belong to one record.
                if bulk {
                    update.activity_date = "2026-01-19T00:00:00Z".into();
                    update.notes = Some(None);
                }
                let before = stored_snapshot(&repository);
                let preview = service.preview_activity_update(update.clone()).unwrap();
                let linked = preview.linked.unwrap();
                assert_eq!(linked.activity_date, counterpart.activity_date);
                assert_eq!(linked.update.notes, None);
                assert_eq!(linked.update.amount, Some(Some(dec!(125))));
                assert_eq!(linked.update.needs_review, Some(false));
                assert_eq!(
                    stored_snapshot(&repository),
                    before,
                    "preview must not write"
                );

                if bulk {
                    let result = service
                        .bulk_mutate_activities(ActivityBulkMutationRequest {
                            creates: vec![],
                            updates: vec![update.clone()],
                            delete_ids: vec![],
                        })
                        .await
                        .unwrap();
                    assert!(result.errors.is_empty(), "{:?}", result.errors);
                } else {
                    service.update_activity(update.clone()).await.unwrap();
                }
                let edited = repository.get_activity(primary_id).unwrap();
                assert_eq!(edited.activity_date, utc(&update.activity_date));
                assert_eq!(
                    edited.notes,
                    update
                        .notes
                        .clone()
                        .unwrap_or_else(|| primary.notes.clone())
                );
                let stored = repository.get_activity(counterpart_id).unwrap();
                assert_eq!(stored.activity_date, counterpart.activity_date);
                assert_eq!(stored.notes, counterpart.notes);
                assert_eq!(stored.amount, Some(dec!(125)));
                assert!(!stored.needs_review);
                for (before, after) in [(primary, edited), (counterpart, stored)] {
                    assert_eq!(after.source_system, before.source_system);
                    assert_eq!(after.source_record_id, before.source_record_id);
                    assert_eq!(after.source_group_id, before.source_group_id);
                    assert_eq!(after.idempotency_key, before.idempotency_key);
                    assert_eq!(after.metadata, before.metadata);
                    assert_eq!(after.activity_type, before.activity_type);
                }
            }
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 24,
            failure_persistence: None,
            ..Default::default()
        })]

        #[test]
        fn transfer_preview_respects_record_provenance(
            out_day in 1u32..11,
            in_day in 11u32..21,
            out_notes in proptest::option::of("[a-z ]{0,24}"),
            in_notes in proptest::option::of("[a-z ]{0,24}"),
            edited_notes in proptest::option::of("[a-z ]{0,24}"),
        ) {
            // Include blank IDs, mixed provenance and account-scoped equal IDs.
            for (out_source, in_source, sourced) in [
                (None, None, false),
                (Some(" "), Some("\t"), false),
                (Some("TRN-test-1"), None, true),
                (None, Some("TRN-test-2"), true),
                (Some("TRN-test-1"), Some("TRN-test-1"), true),
                (Some("TRN-test-1"), Some("TRN-test-2"), true),
            ] {
                for primary_id in ["pair-out", "pair-in"] {
                    let repository = Arc::new(MockActivityRepository::new());
                    seed_sourced_cash_transfer_pair(&repository);
                    for row in repository.activities.lock().unwrap().iter_mut() {
                        let (day, notes, source) = if row.id == "pair-out" {
                            (out_day, &out_notes, out_source)
                        } else {
                            (in_day, &in_notes, in_source)
                        };
                        row.activity_date = utc(&format!("2026-01-{day:02}T00:00:00Z"));
                        row.notes = notes.clone();
                        row.source_record_id = source.map(str::to_string);
                    }
                    let service = preview_test_service(
                        repository.clone(), Arc::new(MockFxService::new())
                    );
                    let primary = repository.get_activity(primary_id).unwrap();
                    let counterpart_id = if primary_id == "pair-out" {
                        "pair-in"
                    } else {
                        "pair-out"
                    };
                    let counterpart = repository.get_activity(counterpart_id).unwrap();
                    let before = stored_snapshot(&repository);
                    let preview = service.preview_activity_update(ActivityUpdate {
                        description: None,
                        unlink_transfer_pair_id: None,
                        split_review: None,
                        id: primary.id.clone(),
                        account_id: primary.account_id.clone(),
                        asset: None,
                        activity_type: primary.activity_type.clone(),
                        subtype: None,
                        activity_date: "2026-01-22T00:00:00Z".into(),
                        quantity: None,
                        unit_price: None,
                        currency: primary.currency.clone(),
                        fee: None,
                        tax: None,
                        amount: Some(Some(dec!(125))),
                        status: None,
                        needs_review: Some(false),
                        notes: Some(edited_notes.clone()),
                        fx_rate: None,
                        metadata: None,
                    }).unwrap();
                    let linked = preview.linked.unwrap();
                    proptest::prop_assert_eq!(preview.activity.activity_date, utc("2026-01-22T00:00:00Z"));
                    proptest::prop_assert_eq!(&preview.activity.update.notes, &Some(edited_notes.clone()));
                    let (expected_date, expected_notes) = if sourced {
                        (counterpart.activity_date, None)
                    } else {
                        (utc("2026-01-22T00:00:00Z"), Some(edited_notes.clone()))
                    };
                    proptest::prop_assert_eq!(linked.activity_date, expected_date);
                    proptest::prop_assert_eq!(&linked.update.notes, &expected_notes);
                    proptest::prop_assert_eq!(linked.update.amount, Some(Some(dec!(125))));
                    proptest::prop_assert_eq!(linked.update.needs_review, Some(false));
                    proptest::prop_assert_eq!(stored_snapshot(&repository), before);
                }
            }
        }
    }

    #[tokio::test]
    async fn transfer_pair_editor_rejects_invalid_dates_before_preserving_source_details() {
        for sourced in [false, true] {
            for date in ["not-a-date", "1969-12-31", "2026-02-30"] {
                let repository = Arc::new(MockActivityRepository::new());
                if sourced {
                    seed_sourced_cash_transfer_pair(&repository);
                } else {
                    seed_internal_cash_transfer_pair(&repository, "manual-pair");
                }
                let service =
                    preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
                let before = stored_snapshot(&repository);
                let result = service
                    .save_internal_transfer_pair(InternalTransferPairRequest {
                        description: None,
                        split_review: None,
                        edited_activity_id: None,
                        transfer_out_id: Some("pair-out".into()),
                        transfer_in_id: Some("pair-in".into()),
                        source_group_id: None,
                        from_account_id: "acc-a".into(),
                        to_account_id: "acc-b".into(),
                        activity_date: date.into(),
                        source_amount: Some(dec!(125)),
                        destination_amount: None,
                        source_currency: "USD".into(),
                        destination_currency: "USD".into(),
                        fx_rate: None,
                        notes: None,
                        transfer_mode: Some("cash".into()),
                    })
                    .await;
                assert!(result.is_err(), "accepted {date}, sourced={sourced}");
                assert_eq!(stored_snapshot(&repository), before);
            }
        }
    }

    #[tokio::test]
    async fn sourced_transfer_pair_editor_preserves_each_legs_details() {
        let repository = Arc::new(MockActivityRepository::new());
        seed_sourced_cash_transfer_pair(&repository);
        let service = preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
        let before = repository.get_activities().unwrap();
        let saved = service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: Some("pair-out".into()),
                transfer_in_id: Some("pair-in".into()),
                source_group_id: None,
                from_account_id: "acc-a".into(),
                to_account_id: "acc-b".into(),
                activity_date: "2026-01-18T00:00:00Z".into(),
                source_amount: Some(dec!(125)),
                destination_amount: None,
                source_currency: "USD".into(),
                destination_currency: "USD".into(),
                fx_rate: None,
                notes: Some("Payment · TRN-test-1".into()),
                transfer_mode: Some("cash".into()),
            })
            .await
            .unwrap();
        for after in [saved.transfer_out, saved.transfer_in] {
            let original = before.iter().find(|row| row.id == after.id).unwrap();
            assert_eq!(after.activity_date, original.activity_date);
            assert_eq!(after.notes, original.notes);
            assert_eq!(after.source_system, original.source_system);
            assert_eq!(after.source_record_id, original.source_record_id);
            assert_eq!(after.source_group_id, original.source_group_id);
            assert_eq!(after.idempotency_key, original.idempotency_key);
            assert_eq!(after.amount, Some(dec!(125)));
        }
    }

    fn seed_cash_fx_pair(repository: &MockActivityRepository) {
        seed_sourced_cash_transfer_pair(repository);
        for leg in repository.activities.lock().unwrap().iter_mut() {
            leg.account_id = "acc-a".into();
            leg.activity_date = utc("2026-01-18T00:00:00Z");
            if leg.id == "pair-in" {
                leg.currency = "EUR".into();
                leg.amount = Some(dec!(90));
            }
            leg.metadata = Some(json!({
                "flow": { "is_external": false },
                "fixture": "preserve",
                "fx": {
                    "sourceCurrency": "USD",
                    "destinationCurrency": "EUR",
                    "sourceAmount": "100",
                    "destinationAmount": "90",
                    "impliedRate": "0.9",
                    "rateSource": "implied_from_import"
                }
            }));
        }
    }

    #[tokio::test]
    async fn transfer_pair_form_scopes_source_details_and_shares_manual_and_fx_dates() {
        for fx in [false, true] {
            for (out_source, in_source) in [
                (None, None),
                (Some("out"), None),
                (None, Some("in")),
                (Some("shared"), Some("shared")),
                (Some("out"), Some("in")),
            ] {
                for selected in ["pair-out", "pair-in"] {
                    for notes in [Some("Corrected record".to_string()), None] {
                        let repository = Arc::new(MockActivityRepository::new());
                        if fx {
                            seed_cash_fx_pair(&repository);
                        } else {
                            seed_sourced_cash_transfer_pair(&repository);
                        }
                        for leg in repository.activities.lock().unwrap().iter_mut() {
                            leg.source_record_id = if leg.id == "pair-out" {
                                out_source
                            } else {
                                in_source
                            }
                            .map(str::to_string);
                        }
                        let events = Arc::new(MockDomainEventSink::new());
                        let service = preview_test_service(
                            repository.clone(),
                            Arc::new(MockFxService::new()),
                        )
                        .with_event_sink(events.clone());
                        let before = repository.get_activities().unwrap();
                        let result = service
                            .save_internal_transfer_pair(InternalTransferPairRequest {
                                description: None,
                                split_review: None,
                                edited_activity_id: Some(selected.into()),
                                transfer_out_id: Some("pair-out".into()),
                                transfer_in_id: Some("pair-in".into()),
                                source_group_id: None,
                                from_account_id: "acc-a".into(),
                                to_account_id: if fx { "acc-a" } else { "acc-b" }.into(),
                                activity_date: "2026-01-12T00:00:00Z".into(),
                                source_amount: Some(dec!(125)),
                                destination_amount: Some(if fx { dec!(112.5) } else { dec!(125) }),
                                source_currency: "USD".into(),
                                destination_currency: if fx { "EUR" } else { "USD" }.into(),
                                fx_rate: None,
                                notes: notes.clone(),
                                transfer_mode: Some("cash".into()),
                            })
                            .await
                            .unwrap();
                        let sourced = out_source.is_some() || in_source.is_some();
                        if fx {
                            assert!(crate::activities::is_contribution_neutral_same_account_cash_fx_conversion(
                                &result.transfer_in, &result.transfer_out
                            ));
                        }
                        for after in [result.transfer_out, result.transfer_in] {
                            let original = before.iter().find(|row| row.id == after.id).unwrap();
                            let expected_date = if fx || !sourced || after.id == selected {
                                utc("2026-01-12T00:00:00Z")
                            } else {
                                original.activity_date
                            };
                            assert_eq!(after.activity_date, expected_date);
                            assert_eq!(
                                after.notes,
                                if !sourced || after.id == selected {
                                    notes.clone()
                                } else {
                                    original.notes.clone()
                                }
                            );
                            assert_eq!(after.source_record_id, original.source_record_id);
                            assert_eq!(after.source_system, original.source_system);
                            assert_eq!(after.source_group_id, original.source_group_id);
                            assert_eq!(after.idempotency_key, original.idempotency_key);
                            assert_eq!(after.status, original.status);
                            assert_eq!(after.needs_review, original.needs_review);
                            assert_eq!(after.fee, original.fee);
                            assert_eq!(
                                after.amount,
                                Some(if fx && after.id == "pair-in" {
                                    dec!(112.5)
                                } else {
                                    dec!(125)
                                })
                            );
                            if fx {
                                assert_eq!(after.metadata.as_ref().unwrap()["fixture"], "preserve");
                                assert_eq!(
                                    after.metadata.as_ref().unwrap()["fx"]["rateSource"],
                                    "implied_from_import"
                                );
                            }
                        }
                        let recorded = events.events();
                        assert_eq!(recorded.len(), 1);
                        match &recorded[0] {
                            DomainEvent::ActivitiesChanged {
                                earliest_activity_at_utc,
                                ..
                            } => {
                                assert_eq!(
                                    *earliest_activity_at_utc,
                                    Some(utc("2026-01-12T00:00:00Z"))
                                );
                            }
                            event => panic!("unexpected event: {event:?}"),
                        }
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn transfer_pair_form_date_scope_follows_the_saved_account_configuration() {
        for was_fx in [false, true] {
            for selected in ["pair-out", "pair-in"] {
                let repository = Arc::new(MockActivityRepository::new());
                if was_fx {
                    seed_cash_fx_pair(&repository);
                } else {
                    seed_sourced_cash_transfer_pair(&repository);
                }
                let service =
                    preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
                let before = repository.get_activities().unwrap();
                let saved = service
                    .save_internal_transfer_pair(InternalTransferPairRequest {
                        description: None,
                        split_review: None,
                        edited_activity_id: Some(selected.into()),
                        transfer_out_id: Some("pair-out".into()),
                        transfer_in_id: Some("pair-in".into()),
                        source_group_id: None,
                        from_account_id: "acc-a".into(),
                        to_account_id: if was_fx { "acc-b" } else { "acc-a" }.into(),
                        activity_date: "2026-01-12T00:00:00Z".into(),
                        source_amount: Some(dec!(100)),
                        destination_amount: Some(dec!(90)),
                        source_currency: "USD".into(),
                        destination_currency: "EUR".into(),
                        fx_rate: None,
                        notes: Some("Corrected record".into()),
                        transfer_mode: Some("cash".into()),
                    })
                    .await
                    .unwrap();
                assert_eq!(
                    saved.transfer_in.account_id == saved.transfer_out.account_id,
                    !was_fx
                );
                for leg in [saved.transfer_out, saved.transfer_in] {
                    let original = before.iter().find(|row| row.id == leg.id).unwrap();
                    assert_eq!(
                        leg.activity_date,
                        if !was_fx || leg.id == selected {
                            utc("2026-01-12T00:00:00Z")
                        } else {
                            original.activity_date
                        }
                    );
                    assert_eq!(
                        leg.notes,
                        if leg.id == selected {
                            Some("Corrected record".into())
                        } else {
                            original.notes.clone()
                        }
                    );
                    assert_eq!(leg.source_record_id, original.source_record_id);
                }
            }
        }
    }

    #[tokio::test]
    async fn transfer_pair_form_rejects_invalid_edit_scope_without_writes() {
        let repository = Arc::new(MockActivityRepository::new());
        seed_sourced_cash_transfer_pair(&repository);
        let service = preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
        let mut request = InternalTransferPairRequest {
            description: None,
            split_review: None,
            edited_activity_id: Some("unrelated-record".into()),
            transfer_out_id: Some("pair-out".into()),
            transfer_in_id: Some("pair-in".into()),
            source_group_id: None,
            from_account_id: "acc-a".into(),
            to_account_id: "acc-b".into(),
            activity_date: "2026-01-19T00:00:00Z".into(),
            source_amount: Some(dec!(125)),
            destination_amount: None,
            source_currency: "USD".into(),
            destination_currency: "USD".into(),
            fx_rate: None,
            notes: None,
            transfer_mode: Some("cash".into()),
        };
        let before = stored_snapshot(&repository);
        assert!(service
            .save_internal_transfer_pair(request.clone())
            .await
            .is_err());
        assert_eq!(stored_snapshot(&repository), before);
        request.transfer_out_id = None;
        request.transfer_in_id = None;
        assert!(service
            .save_internal_transfer_pair(request.clone())
            .await
            .is_err());
        assert_eq!(stored_snapshot(&repository), before);
        let mut legacy = serde_json::to_value(&request).unwrap();
        legacy.as_object_mut().unwrap().remove("editedActivityId");
        assert!(
            serde_json::from_value::<InternalTransferPairRequest>(legacy)
                .unwrap()
                .edited_activity_id
                .is_none()
        );
    }

    #[tokio::test]
    async fn fx_transfer_leg_date_edits_stay_shared_in_preview_single_and_bulk_updates() {
        for bulk in [false, true] {
            for selected in ["pair-out", "pair-in"] {
                let repository = Arc::new(MockActivityRepository::new());
                seed_cash_fx_pair(&repository);
                let service =
                    preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
                let primary = repository.get_activity(selected).unwrap();
                let counterpart_id = if selected == "pair-out" {
                    "pair-in"
                } else {
                    "pair-out"
                };
                let counterpart = repository.get_activity(counterpart_id).unwrap();
                let mut update =
                    create_test_activity_update(selected, "acc-a", None, &primary.currency);
                update.amount = None;
                update.activity_type = primary.activity_type.clone();
                update.activity_date = "2026-01-19T00:00:00Z".into();
                update.notes = Some(Some("Corrected description".into()));
                let before = stored_snapshot(&repository);
                let preview = service.preview_activity_update(update.clone()).unwrap();
                assert_eq!(
                    preview.linked.as_ref().unwrap().activity_date,
                    utc(&update.activity_date)
                );
                assert_eq!(preview.linked.unwrap().update.notes, None);
                assert_eq!(stored_snapshot(&repository), before);
                if bulk {
                    let saved = service
                        .bulk_mutate_activities(ActivityBulkMutationRequest {
                            creates: vec![],
                            updates: vec![update.clone()],
                            delete_ids: vec![],
                        })
                        .await
                        .unwrap();
                    assert!(saved.errors.is_empty(), "{:?}", saved.errors);
                } else {
                    service.update_activity(update.clone()).await.unwrap();
                }
                assert_eq!(
                    repository.get_activity(selected).unwrap().notes,
                    update.notes.flatten()
                );
                let saved = repository.get_activity(counterpart_id).unwrap();
                assert_eq!(saved.activity_date, utc(&update.activity_date));
                assert_eq!(saved.notes, counterpart.notes);
            }
        }
    }

    #[tokio::test]
    async fn preview_activity_update_mirrors_onto_the_linked_leg() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        seed_internal_cash_transfer_pair(&activity_repository, "group-internal");
        let activity_service =
            preview_test_service(activity_repository.clone(), Arc::new(MockFxService::new()));
        let before = stored_snapshot(&activity_repository);

        let update = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: "pair-out".to_string(),
            account_id: "acc-a".to_string(),
            asset: None,
            activity_type: "TRANSFER_OUT".to_string(),
            subtype: None,
            activity_date: "2024-02-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(dec!(150))),
            status: None,
            needs_review: None,
            notes: Some(Some("rent".to_string())),
            fx_rate: None,
            metadata: None,
        };
        let preview = activity_service
            .preview_activity_update(update)
            .expect("preview");

        let linked = preview.linked.expect("the other leg");
        assert_eq!(linked.existing.id, "pair-in");
        assert_eq!(linked.update.account_id, "acc-b");
        assert_eq!(linked.activity_date, utc("2024-02-01T00:00:00Z"));
        assert_eq!(linked.update.amount, Some(Some(dec!(150))));
        assert_eq!(
            linked
                .update
                .notes
                .as_ref()
                .and_then(|notes| notes.as_deref()),
            Some("rent")
        );
        assert_eq!(stored_snapshot(&activity_repository), before);
    }

    #[tokio::test]
    async fn preview_activity_update_rejects_what_the_update_rejects_and_symbols() {
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository.add_activity(create_stored_activity("buy-1", "acc-1", Some("NESN")));
        let activity_service =
            preview_test_service(activity_repository.clone(), Arc::new(MockFxService::new()));
        let before = stored_snapshot(&activity_repository);
        let update = || create_test_activity_update("buy-1", "acc-1", None, "USD");
        let asset = |id: Option<&str>, symbol: Option<&str>| {
            Some(AssetResolutionInput {
                id: id.map(str::to_string),
                symbol: symbol.map(str::to_string),
                ..Default::default()
            })
        };

        let mut missing_activity = update();
        missing_activity.id = "missing".to_string();
        let mut missing_asset = update();
        missing_asset.asset = asset(Some("NOT-STORED"), None);
        let mut invalid_date = update();
        invalid_date.activity_date = "15/01/2024".to_string();
        let mut card_account = update();
        card_account.account_id = "acc-card".to_string();
        for (case, invalid) in [
            ("missing activity", missing_activity),
            ("asset not stored", missing_asset),
            ("invalid date", invalid_date),
            ("type not allowed for the account", card_account),
        ] {
            let preview_error = activity_service
                .preview_activity_update(invalid.clone())
                .expect_err(case)
                .to_string();
            let update_error = activity_service
                .update_activity(invalid)
                .await
                .expect_err(case)
                .to_string();
            assert_eq!(preview_error, update_error, "{case}");
        }

        // Resolving a symbol may create an asset, so a preview refuses it.
        let mut symbol = update();
        symbol.asset = asset(None, Some("AAPL"));
        let error = activity_service
            .preview_activity_update(symbol)
            .expect_err("symbol")
            .to_string();
        assert!(error.contains("not by symbol"), "{error}");
        assert_eq!(stored_snapshot(&activity_repository), before);
    }

    fn cash_balance_service(accounts: Vec<Account>, activities: Vec<Activity>) -> ActivityService {
        let account_service = Arc::new(MockAccountService::new());
        for account in accounts {
            account_service.add_account(account);
        }
        let activity_repository = Arc::new(MockActivityRepository::new());
        activity_repository
            .activities
            .lock()
            .unwrap()
            .extend(activities);
        ActivityService::new(
            activity_repository,
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        )
    }

    fn cash_row(
        id: &str,
        account_id: &str,
        activity_type: &str,
        day: u32,
        amount: Decimal,
    ) -> Activity {
        let mut activity = create_stored_activity(id, account_id, None);
        activity.activity_type = activity_type.to_string();
        activity.activity_date = format!("2026-04-{day:02}T00:00:00Z").parse().unwrap();
        activity.quantity = None;
        activity.unit_price = None;
        activity.amount = Some(amount);
        activity
    }

    fn page_row(id: &str, account_id: &str) -> ActivityDetails {
        ActivityDetails {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: String::new(),
            activity_type: "WITHDRAWAL".to_string(),
            subtype: None,
            status: ActivityStatus::Posted,
            date: "2026-04-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            needs_review: false,
            comment: None,
            fx_rate: None,
            created_at: "2026-04-01T00:00:00Z".to_string(),
            updated_at: "2026-04-01T00:00:00Z".to_string(),
            account_name: "Account".to_string(),
            account_currency: "USD".to_string(),
            asset_symbol: String::new(),
            asset_name: None,
            exchange_mic: None,
            asset_pricing_mode: "NONE".to_string(),
            instrument_type: None,
            asset_contract_multiplier: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified: false,
            metadata: None,
            asset_quote_ccy: None,
            cash_balance: None,
            cash_balance_currency: None,
            cash_balance_scope: None,
        }
    }

    fn page(rows: Vec<ActivityDetails>) -> ActivitySearchResponse {
        ActivitySearchResponse {
            meta: ActivitySearchResponseMeta {
                total_row_count: rows.len() as i64,
            },
            data: rows,
        }
    }

    fn cash_account(id: &str, account_type: &str) -> Account {
        let mut account = create_test_account(id, "USD");
        account.account_type = account_type.to_string();
        account
    }

    fn balance_of(response: &ActivitySearchResponse, id: &str) -> Option<(String, String)> {
        let row = response
            .data
            .iter()
            .find(|row| row.id == id)
            .expect("row on the page");
        Some((
            row.cash_balance.clone()?,
            row.cash_balance_currency.clone()?,
        ))
    }

    #[tokio::test]
    async fn attach_cash_balances_balances_a_page_from_the_whole_history() {
        let service = cash_balance_service(
            vec![cash_account("checking", "CASH")],
            vec![
                cash_row("opening", "checking", "DEPOSIT", 1, dec!(100)),
                cash_row("rent", "checking", "WITHDRAWAL", 2, dec!(30)),
                cash_row("coffee", "checking", "WITHDRAWAL", 3, dec!(20)),
            ],
        );
        // A second page: the opening deposit is on an earlier page.
        let mut response = page(vec![
            page_row("coffee", "checking"),
            page_row("rent", "checking"),
        ]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(
            balance_of(&response, "coffee"),
            Some(("50".to_string(), "USD".to_string()))
        );
        assert_eq!(
            balance_of(&response, "rent"),
            Some(("70".to_string(), "USD".to_string()))
        );
    }

    #[tokio::test]
    async fn attach_cash_balances_balances_each_eligible_account_from_its_own_history() {
        let service = cash_balance_service(
            vec![
                cash_account("checking", "CASH"),
                cash_account("savings", "CASH"),
                cash_account("brokerage", "SECURITIES"),
            ],
            vec![
                cash_row("pay", "checking", "DEPOSIT", 1, dec!(100)),
                cash_row("rent", "checking", "WITHDRAWAL", 2, dec!(30)),
                cash_row("save", "savings", "DEPOSIT", 1, dec!(500)),
                cash_row("funding", "brokerage", "DEPOSIT", 1, dec!(100)),
            ],
        );
        let mut response = page(vec![
            page_row("rent", "checking"),
            page_row("save", "savings"),
            page_row("funding", "brokerage"),
        ]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(
            balance_of(&response, "rent"),
            Some(("70".to_string(), "USD".to_string()))
        );
        assert_eq!(
            balance_of(&response, "save"),
            Some(("500".to_string(), "USD".to_string()))
        );
        assert_eq!(balance_of(&response, "funding"), None);
    }

    fn scope_of(response: &ActivitySearchResponse, id: &str) -> Option<CashBalanceScope> {
        response
            .data
            .iter()
            .find(|row| row.id == id)
            .expect("row on the page")
            .cash_balance_scope
    }

    fn page_row_on(id: &str, account_id: &str, date: &str) -> ActivityDetails {
        ActivityDetails {
            date: date.to_string(),
            ..page_row(id, account_id)
        }
    }

    /// A day's valuation carrying only the cash the balances read.
    fn day_valuation(account_id: &str, day: &str, cash: Decimal) -> DailyAccountValuation {
        let valuation_date: NaiveDate = day.parse().unwrap();
        DailyAccountValuation {
            id: format!("{account_id}_{valuation_date}"),
            account_id: account_id.to_string(),
            valuation_date,
            account_currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: dec!(1),
            cash_balance: cash,
            investment_market_value: Decimal::ZERO,
            total_value: cash,
            cost_basis: Decimal::ZERO,
            book_basis: Decimal::ZERO,
            net_contribution: Decimal::ZERO,
            cash_balance_base: cash,
            investment_market_value_base: Decimal::ZERO,
            total_value_base: cash,
            cost_basis_base: Decimal::ZERO,
            book_basis_base: Decimal::ZERO,
            net_contribution_base: Decimal::ZERO,
            external_inflow_base: Decimal::ZERO,
            external_outflow_base: Decimal::ZERO,
            external_flow_source: ExternalFlowSource::Unknown,
            performance_eligible_value_base: cash,
            value_status: ValuationStatus::Complete,
            basis_status: BasisStatus::NotApplicable,
            calculated_at: Utc::now(),
        }
    }

    async fn with_valuations(
        service: ActivityService,
        valuations: Vec<DailyAccountValuation>,
    ) -> ActivityService {
        let repository = Arc::new(InMemoryValuationRepository::default());
        for valuation in valuations {
            repository
                .replace_valuations_for_account(
                    &valuation.account_id.clone(),
                    Some(valuation.valuation_date),
                    &[valuation],
                )
                .await
                .expect("store valuation");
        }
        service.with_valuation_repository(repository)
    }

    #[tokio::test]
    async fn attach_cash_balances_marks_running_balances_as_row_balances() {
        let service = cash_balance_service(
            vec![cash_account("checking", "CASH")],
            vec![cash_row("opening", "checking", "DEPOSIT", 1, dec!(100))],
        );
        let mut response = page(vec![page_row("opening", "checking")]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(scope_of(&response, "opening"), Some(CashBalanceScope::Row));
    }

    #[tokio::test]
    async fn attach_cash_balances_gives_other_accounts_their_day_end_cash() {
        let service = with_valuations(
            cash_balance_service(vec![cash_account("brokerage", "SECURITIES")], vec![]),
            vec![
                day_valuation("brokerage", "2026-04-01", dec!(900)),
                day_valuation("brokerage", "2026-04-02", dec!(750)),
            ],
        )
        .await;
        let mut draft = page_row_on("draft", "brokerage", "2026-04-02T16:00:00Z");
        draft.status = ActivityStatus::Draft;
        let mut response = page(vec![
            page_row_on("future", "brokerage", "2026-04-03T10:00:00Z"),
            draft,
            page_row_on("dividend", "brokerage", "2026-04-02T15:00:00Z"),
            page_row_on("buy", "brokerage", "2026-04-02T10:00:00Z"),
            page_row_on("deposit", "brokerage", "2026-04-01T10:00:00Z"),
        ]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        // Every posted row of a day carries that day's closing cash.
        for id in ["dividend", "buy"] {
            assert_eq!(
                balance_of(&response, id),
                Some(("750".to_string(), "USD".to_string()))
            );
            assert_eq!(scope_of(&response, id), Some(CashBalanceScope::Day));
        }
        assert_eq!(
            balance_of(&response, "deposit"),
            Some(("900".to_string(), "USD".to_string()))
        );
        // A draft is not in the engine; a day without a valuation has none.
        assert_eq!(balance_of(&response, "draft"), None);
        assert_eq!(balance_of(&response, "future"), None);
    }

    #[tokio::test]
    async fn attach_cash_balances_dates_rows_in_the_configured_timezone() {
        let service = with_valuations(
            cash_balance_service(vec![cash_account("brokerage", "SECURITIES")], vec![]),
            vec![
                day_valuation("brokerage", "2026-04-01", dec!(900)),
                day_valuation("brokerage", "2026-04-02", dec!(750)),
            ],
        )
        .await
        .with_timezone(Arc::new(std::sync::RwLock::new(
            "America/Toronto".to_string(),
        )));
        // 02:00 UTC on April 2 is still April 1 in Toronto.
        let mut response = page(vec![page_row_on(
            "late",
            "brokerage",
            "2026-04-02T02:00:00Z",
        )]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(
            balance_of(&response, "late"),
            Some(("900".to_string(), "USD".to_string()))
        );
    }

    #[tokio::test]
    async fn attach_cash_balances_leaves_an_unavailable_day_without_a_balance() {
        // A USD account holding CAD with no CAD->USD rate: the engine leaves
        // the CAD out of the day's cash and marks the day unavailable.
        let unavailable = DailyAccountValuation {
            value_status: ValuationStatus::Unavailable,
            ..day_valuation("brokerage", "2026-04-02", dec!(0))
        };
        let service = with_valuations(
            cash_balance_service(vec![cash_account("brokerage", "SECURITIES")], vec![]),
            vec![
                day_valuation("brokerage", "2026-04-01", dec!(900)),
                unavailable,
            ],
        )
        .await;
        let mut response = page(vec![
            page_row_on("unconverted", "brokerage", "2026-04-02T10:00:00Z"),
            page_row_on("deposit", "brokerage", "2026-04-01T10:00:00Z"),
        ]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(balance_of(&response, "unconverted"), None);
        assert_eq!(scope_of(&response, "unconverted"), None);
        assert_eq!(
            balance_of(&response, "deposit"),
            Some(("900".to_string(), "USD".to_string()))
        );
    }

    #[tokio::test]
    async fn attach_cash_balances_skips_rows_stored_without_a_timezone() {
        let service = with_valuations(
            cash_balance_service(vec![cash_account("brokerage", "SECURITIES")], vec![]),
            vec![
                day_valuation("brokerage", "2026-04-01", dec!(900)),
                day_valuation("brokerage", "2026-04-02", dec!(750)),
            ],
        )
        .await
        .with_timezone(Arc::new(std::sync::RwLock::new(
            "America/Toronto".to_string(),
        )));
        // Older rows store SQLite's own timestamp shape or a bare date: the
        // engine reads them as UTC, a list as local time, so the day of their
        // closing cash and the day they show can differ.
        let mut response = page(vec![
            page_row_on("sqlite-shape", "brokerage", "2026-04-02 10:00:00.250"),
            page_row_on("bare-date", "brokerage", "2026-04-02"),
            page_row_on("zoned", "brokerage", "2026-04-02T14:00:00Z"),
        ]);

        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(balance_of(&response, "sqlite-shape"), None);
        assert_eq!(balance_of(&response, "bare-date"), None);
        assert_eq!(
            balance_of(&response, "zoned"),
            Some(("750".to_string(), "USD".to_string()))
        );
    }

    #[tokio::test]
    async fn attach_cash_balances_gives_a_cash_account_holding_securities_its_day_end_cash() {
        let mut trade = create_stored_activity("trade", "checking", Some("asset-aapl"));
        trade.activity_date = "2026-04-02T00:00:00Z".parse().unwrap();
        let service = with_valuations(
            cash_balance_service(
                vec![cash_account("checking", "CASH")],
                vec![
                    cash_row("deposit", "checking", "DEPOSIT", 1, dec!(100)),
                    trade,
                ],
            ),
            vec![day_valuation("checking", "2026-04-01", dec!(100))],
        )
        .await;

        let mut response = page(vec![page_row("deposit", "checking")]);
        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(
            balance_of(&response, "deposit"),
            Some(("100".to_string(), "USD".to_string()))
        );
        assert_eq!(scope_of(&response, "deposit"), Some(CashBalanceScope::Day));
    }

    #[tokio::test]
    async fn attach_cash_balances_skips_holdings_tracked_accounts() {
        let mut manual = cash_account("manual", "SECURITIES");
        manual.tracking_mode = crate::accounts::TrackingMode::Holdings;
        let service = with_valuations(
            cash_balance_service(vec![manual], vec![]),
            vec![day_valuation("manual", "2026-04-01", dec!(500))],
        )
        .await;

        let mut response = page(vec![page_row("snapshot-day", "manual")]);
        service
            .attach_cash_balances(&mut response)
            .await
            .expect("attach balances");

        assert_eq!(balance_of(&response, "snapshot-day"), None);
    }

    #[test]
    fn a_row_without_a_balance_serializes_null_balance_fields() {
        let mut row = page_row("deposit", "checking");
        let json = serde_json::to_value(&row).expect("serialize row");
        assert_eq!(json.get("cashBalance"), Some(&serde_json::Value::Null));
        assert_eq!(
            json.get("cashBalanceCurrency"),
            Some(&serde_json::Value::Null)
        );

        assert_eq!(json.get("cashBalanceScope"), Some(&serde_json::Value::Null));

        row.cash_balance = Some("70".to_string());
        row.cash_balance_currency = Some("USD".to_string());
        row.cash_balance_scope = Some(CashBalanceScope::Day);
        let json = serde_json::to_value(&row).expect("serialize row");
        assert_eq!(json["cashBalance"], "70");
        assert_eq!(json["cashBalanceCurrency"], "USD");
        assert_eq!(json["cashBalanceScope"], "DAY");
    }
    #[tokio::test]
    async fn internal_pair_preview_does_not_register_new_fx_or_emit_events() {
        let repository = Arc::new(MockActivityRepository::new());
        seed_cash_fx_pair(&repository);
        let fx = Arc::new(MockFxService::new());
        let events = Arc::new(MockDomainEventSink::new());
        let service =
            preview_test_service(repository.clone(), fx.clone()).with_event_sink(events.clone());
        let request = InternalTransferPairRequest {
            description: None,
            split_review: None,
            edited_activity_id: Some("pair-out".into()),
            transfer_out_id: Some("pair-out".into()),
            transfer_in_id: Some("pair-in".into()),
            source_group_id: None,
            from_account_id: "acc-a".into(),
            to_account_id: "acc-a".into(),
            activity_date: "2026-01-19T00:00:00Z".into(),
            source_amount: Some(dec!(100)),
            destination_amount: Some(dec!(14000)),
            source_currency: "USD".into(),
            destination_currency: "JPY".into(),
            fx_rate: None,
            notes: None,
            transfer_mode: Some("cash".into()),
        };
        let before = stored_snapshot(&repository);
        let effects = service
            .review_internal_transfer_pair_split_effects(request.clone())
            .await
            .unwrap();
        assert_eq!(effects.len(), 2);
        assert!(
            fx.get_registered_pairs().is_empty(),
            "Preview must not register FX assets or start their quote sync"
        );
        assert!(events.events().is_empty());
        assert_eq!(stored_snapshot(&repository), before);
        service.save_internal_transfer_pair(request).await.unwrap();
        assert!(
            fx.get_registered_pairs()
                .contains(&("JPY".into(), "USD".into())),
            "Commit must retain its existing FX registration"
        );
        assert!(events
            .events()
            .iter()
            .any(|event| matches!(event, DomainEvent::ActivitiesChanged { .. })));
    }

    fn conversion_fixture() -> (ActivityService, Arc<MockActivityRepository>) {
        let accounts = Arc::new(MockAccountService::new());
        accounts.add_account(create_test_account("acc-1", "USD"));
        accounts.add_account(create_test_account("acc-2", "USD"));
        let assets = Arc::new(MockAssetService::new());
        for id in ["fund-a", "fund-b", "fund-c"] {
            assets.add_asset(create_test_asset(id, "USD"));
        }
        let repository = Arc::new(MockActivityRepository::new());
        let service = ActivityService::new(
            repository.clone(),
            accounts,
            assets,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, repository)
    }

    fn conversion_row(id: &str, subtype: &str, asset: &str, quantity: Decimal) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: Some(id.into()),
            account_id: "acc-1".into(),
            asset: Some(AssetResolutionInput {
                id: Some(asset.into()),
                ..Default::default()
            }),
            activity_type: "ADJUSTMENT".into(),
            subtype: Some(subtype.into()),
            activity_date: "2026-02-03".into(),
            quantity: Some(quantity),
            unit_price: None,
            currency: "USD".into(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: Some("conv-1".into()),
            idempotency_key: None,
            import_run_id: None,
        }
    }

    async fn create_conversion(service: &ActivityService) {
        let created = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    conversion_row("out", "CONVERSION_OUT", "fund-a", dec!(25)),
                    conversion_row("in", "CONVERSION_IN", "fund-b", dec!(40)),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(created.errors.is_empty(), "{:?}", created.errors);
    }

    fn conversion_update(id: &str, account_id: &str) -> ActivityUpdate {
        let mut update = create_test_activity_update(id, account_id, None, "USD");
        update.activity_type = "ADJUSTMENT".into();
        update.activity_date = "2026-02-03".into();
        update.quantity = None;
        update.unit_price = None;
        update.fee = None;
        update.amount = None;
        update
    }

    #[tokio::test]
    async fn a_conversion_is_written_as_a_pair_and_looked_up_from_either_row() {
        let (service, repository) = conversion_fixture();
        let lone = service
            .create_activity(conversion_row("out", "CONVERSION_OUT", "fund-a", dec!(25)))
            .await
            .unwrap_err();
        assert!(lone.to_string().contains("written as a pair"), "{lone}");

        let one_asset = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    conversion_row("out", "CONVERSION_OUT", "fund-a", dec!(25)),
                    conversion_row("in", "CONVERSION_IN", "fund-a", dec!(40)),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!one_asset.errors.is_empty());
        assert!(repository.get_activities().unwrap().is_empty());

        create_conversion(&service).await;
        assert_eq!(repository.get_activities().unwrap().len(), 2);
        for id in ["out", "in"] {
            let pair = service
                .get_transfer_pair_for_activity(id.into())
                .unwrap()
                .expect("the conversion is a pair");
            assert_eq!(pair.transfer_out.id, "out");
            assert_eq!(pair.transfer_in.id, "in");
        }
    }

    #[tokio::test]
    async fn a_conversion_row_edit_moves_the_other_row_and_keeps_the_pair() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;

        let mut edit = conversion_update("out", "acc-2");
        edit.activity_date = "2026-02-05".into();
        edit.quantity = Some(Some(dec!(20)));
        edit.notes = Some(Some("switch".into()));
        service.update_activity(edit).await.unwrap();
        let leaving = repository.get_activity("out").unwrap();
        let arriving = repository.get_activity("in").unwrap();
        assert_eq!(leaving.quantity, Some(dec!(20)));
        assert_eq!(arriving.quantity, Some(dec!(40)));
        assert_eq!(arriving.account_id, "acc-2");
        assert_eq!(arriving.activity_date, leaving.activity_date);
        assert_eq!(arriving.notes.as_deref(), Some("switch"));

        let mut retype = conversion_update("in", "acc-2");
        retype.activity_type = "BUY".into();
        retype.quantity = Some(Some(dec!(1)));
        retype.unit_price = Some(Some(dec!(10)));
        retype.amount = Some(Some(dec!(10)));
        let error = service.update_activity(retype).await.unwrap_err();
        assert!(error.to_string().contains("keeps its type"), "{error}");

        let mut one_asset = conversion_update("in", "acc-2");
        one_asset.activity_date = "2026-02-05".into();
        one_asset.asset = Some(AssetResolutionInput {
            id: Some("fund-a".into()),
            ..Default::default()
        });
        let error = service.update_activity(one_asset).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
        assert_eq!(
            repository.get_activity("in").unwrap().asset_id.as_deref(),
            Some("fund-b")
        );
    }

    #[tokio::test]
    async fn deleting_either_conversion_row_deletes_both() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;
        service.delete_activity("in".into()).await.unwrap();
        assert!(repository.get_activities().unwrap().is_empty());

        create_conversion(&service).await;
        let deleted = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![],
                delete_ids: vec!["out".into()],
            })
            .await
            .unwrap();
        assert!(deleted.errors.is_empty(), "{:?}", deleted.errors);
        assert!(repository.get_activities().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_row_added_to_a_conversion_group_is_refused() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;
        let mut extra = conversion_row("extra", "", "fund-a", dec!(1));
        extra.activity_type = "BUY".into();
        extra.subtype = None;
        extra.unit_price = Some(dec!(10));
        extra.amount = Some(dec!(10));
        let error = service.create_activity(extra).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_padded_conversion_group_is_the_same_group() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;

        // The engine trims group ids: " conv-1 " would join the stored pair.
        let padded = |id: &str, subtype: &str, asset: &str| {
            let mut row = conversion_row(id, subtype, asset, dec!(1));
            row.source_group_id = Some(" conv-1 ".into());
            row
        };
        let joined = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    padded("out-2", "CONVERSION_OUT", "fund-a"),
                    padded("in-2", "CONVERSION_IN", "fund-b"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!joined.errors.is_empty());
        assert_eq!(repository.get_activities().unwrap().len(), 2);

        // A new pair's group is stored trimmed, so the lookup finds it.
        let mut leaving = padded("out-3", "CONVERSION_OUT", "fund-a");
        leaving.source_group_id = Some(" conv-3 ".into());
        let mut arriving = padded("in-3", "CONVERSION_IN", "fund-b");
        arriving.source_group_id = Some("conv-3".into());
        let created = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![leaving, arriving],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(created.errors.is_empty(), "{:?}", created.errors);
        let stored = repository.get_activity("out-3").unwrap();
        assert_eq!(stored.source_group_id.as_deref(), Some("conv-3"));
        let pair = service
            .get_transfer_pair_for_activity("out-3".into())
            .unwrap()
            .expect("the padded pair is a pair");
        assert_eq!(pair.transfer_in.id, "in-3");
    }

    #[tokio::test]
    async fn a_conversion_group_holds_its_pair_only() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;

        // A draft pair would pair on its own, but deleting it would delete the
        // posted pair too: storage deletes a row's whole group.
        let draft = |id: &str, subtype: &str, asset: &str| {
            let mut row = conversion_row(id, subtype, asset, dec!(1));
            row.status = Some(ActivityStatus::Draft);
            row
        };
        let joined = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    draft("out-2", "CONVERSION_OUT", "fund-a"),
                    draft("in-2", "CONVERSION_IN", "fund-b"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!joined.errors.is_empty());

        let mut stray = conversion_row("stray", "", "fund-a", dec!(1));
        stray.activity_type = "BUY".into();
        stray.subtype = None;
        stray.unit_price = Some(dec!(10));
        stray.amount = Some(dec!(10));
        stray.status = Some(ActivityStatus::Draft);
        let error = service.create_activity(stray).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    /// fund-b arrives by one conversion and leaves by the next, on one day and
    /// with the same units: its two rows differ only by direction, which their
    /// keys must carry (storage keeps keys unique).
    #[tokio::test]
    async fn a_chain_of_conversions_on_one_day_keeps_its_rows_apart() {
        let (service, repository) = conversion_fixture();
        let row = |id: &str, subtype: &str, asset: &str, quantity, group: &str| {
            let mut row = conversion_row(id, subtype, asset, quantity);
            row.source_group_id = Some(group.into());
            row
        };
        let created = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    row("ab-out", "CONVERSION_OUT", "fund-a", dec!(25), "g-ab"),
                    row("ab-in", "CONVERSION_IN", "fund-b", dec!(40), "g-ab"),
                    row("bc-out", "CONVERSION_OUT", "fund-b", dec!(40), "g-bc"),
                    row("bc-in", "CONVERSION_IN", "fund-c", dec!(10), "g-bc"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(created.errors.is_empty(), "{:?}", created.errors);
        let key = |id: &str| repository.get_activity(id).unwrap().idempotency_key;
        assert!(key("ab-in").is_some());
        assert_ne!(key("ab-in"), key("bc-out"));
    }

    /// A transfer pair saved with a group of its own cannot join a
    /// conversion's: deleting either would then delete all four rows.
    #[tokio::test]
    async fn a_transfer_pair_cannot_join_a_conversion_group() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;
        let error = service
            .save_internal_transfer_pair(InternalTransferPairRequest {
                description: None,
                split_review: None,
                edited_activity_id: None,
                transfer_out_id: None,
                transfer_in_id: None,
                source_group_id: Some("conv-1".to_string()),
                from_account_id: "acc-1".to_string(),
                to_account_id: "acc-2".to_string(),
                activity_date: "2026-02-03T20:00:00Z".to_string(),
                source_amount: Some(dec!(100)),
                destination_amount: Some(dec!(100)),
                source_currency: "USD".to_string(),
                destination_currency: "USD".to_string(),
                fx_rate: None,
                notes: None,
                transfer_mode: Some("cash".to_string()),
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    /// A preview refuses what the save refuses.
    #[tokio::test]
    async fn an_update_preview_refuses_an_edit_that_breaks_a_conversion() {
        let (service, _) = conversion_fixture();
        create_conversion(&service).await;
        let mut fee = conversion_update("out", "acc-1");
        fee.fee = Some(Some(dec!(1)));
        let error = service.preview_activity_update(fee).unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
    }

    /// One fund converted into two others the same day, by the same units:
    /// the two leaving rows differ only by their conversion.
    #[tokio::test]
    async fn one_fund_converted_into_two_on_one_day_keeps_its_rows_apart() {
        let (service, repository) = conversion_fixture();
        for (group, to) in [("g-ab", "fund-b"), ("g-ac", "fund-c")] {
            let mut leaving =
                conversion_row(&format!("{group}-out"), "CONVERSION_OUT", "fund-a", dec!(5));
            leaving.source_group_id = Some(group.into());
            let mut arriving = conversion_row(&format!("{group}-in"), "CONVERSION_IN", to, dec!(5));
            arriving.source_group_id = Some(group.into());
            let created = service
                .bulk_mutate_activities(ActivityBulkMutationRequest {
                    creates: vec![leaving, arriving],
                    updates: vec![],
                    delete_ids: vec![],
                })
                .await
                .unwrap();
            assert!(created.errors.is_empty(), "{:?}", created.errors);
        }
        let key = |id: &str| repository.get_activity(id).unwrap().idempotency_key;
        assert_ne!(key("g-ab-out"), key("g-ac-out"));
    }

    /// An imported row other than a conversion row brings no group: it cannot
    /// join a pair already stored.
    #[test]
    fn an_imported_row_brings_a_group_only_for_a_conversion() {
        let row = |activity_type: &str, subtype: Option<&str>| -> ActivityImport {
            serde_json::from_value(json!({
                "date": "2026-02-03", "symbol": "fund-a", "activityType": activity_type,
                "subtype": subtype, "quantity": "1", "currency": "USD", "accountId": "acc-1",
                "sourceGroupId": " g-1 ", "isDraft": false, "isValid": true
            }))
            .unwrap()
        };
        let group = |import: ActivityImport| NewActivity::from(import).source_group_id;
        assert_eq!(
            group(row("ADJUSTMENT", Some("CONVERSION_OUT"))).as_deref(),
            Some("g-1")
        );
        assert_eq!(group(row("TRANSFER_IN", None)), None);
        assert_eq!(group(row("ADJUSTMENT", Some("RETURN_OF_CAPITAL"))), None);
        assert_eq!(group(row("TRANSFER_OUT", Some("CONVERSION_OUT"))), None);
    }

    /// The import check flags a conversion row whose other row is not in the
    /// batch, on its row, and leaves a whole pair alone.
    #[tokio::test]
    async fn the_import_check_flags_a_conversion_row_without_its_pair() {
        let (service, _) = conversion_fixture();
        let row = |subtype: &str, asset: &str, group: Option<&str>| -> ActivityImport {
            serde_json::from_value(json!({
                "date": "2026-02-03", "symbol": asset, "assetId": asset, "quoteCcy": "USD",
                "activityType": "ADJUSTMENT", "subtype": subtype, "quantity": "5",
                "currency": "USD", "accountId": "acc-1", "sourceGroupId": group,
                "isDraft": false, "isValid": true
            }))
            .unwrap()
        };
        let checked = service
            .check_activities_import(vec![
                row("CONVERSION_OUT", "fund-a", None),
                row("CONVERSION_IN", "fund-b", Some("g-lone")),
                row("CONVERSION_OUT", "fund-a", Some("g-ab")),
                row("CONVERSION_IN", "fund-b", Some("g-ab")),
                row("CONVERSION_OUT", "fund-a", None),
            ])
            .await
            .unwrap();
        let flagged = |row: &ActivityImport| {
            row.errors.as_ref().is_some_and(|errors| {
                errors
                    .values()
                    .flatten()
                    .any(|message| message.contains("written as a pair"))
            })
        };
        assert!(flagged(&checked[0]) && !checked[0].is_valid);
        assert!(flagged(&checked[1]));
        assert!(!flagged(&checked[2]), "{:?}", checked[2].errors);
        assert!(!flagged(&checked[3]), "{:?}", checked[3].errors);
        assert!(flagged(&checked[4]) && !checked[4].is_valid);
    }

    /// A conversion row of an import, for the import check (issue #2452).
    fn conversion_import(subtype: &str, asset: &str, account: &str, group: &str) -> ActivityImport {
        serde_json::from_value(json!({
            "date": "2026-02-03", "symbol": asset, "assetId": asset, "quoteCcy": "USD",
            "activityType": "ADJUSTMENT", "subtype": subtype, "quantity": "5",
            "currency": "USD", "accountId": account, "sourceGroupId": group,
            "isDraft": false, "isValid": true
        }))
        .unwrap()
    }

    fn refused_as_pair(row: &ActivityImport) -> bool {
        row.errors.as_ref().is_some_and(|errors| {
            errors
                .values()
                .flatten()
                .any(|message| message.contains("written as a pair"))
        })
    }

    fn flagged_conversion(row: &ActivityImport) -> bool {
        row.errors.as_ref().is_some_and(|errors| {
            errors
                .values()
                .flatten()
                .any(|message| message.contains("conversion"))
        })
    }

    /// The import check refuses what the import refuses: a conversion whose
    /// group already has rows, in another account too, is flagged on its rows,
    /// and the rest of the file then imports.
    #[tokio::test]
    async fn the_import_check_flags_a_conversion_joining_a_stored_group() {
        for repeated in [false, true] {
            let (service, repository) = conversion_fixture();
            // Stores "out" and "in" in acc-1, group "conv-1".
            create_conversion(&service).await;
            let mut rows = vec![
                conversion_import("CONVERSION_OUT", "fund-a", "acc-2", "conv-1"),
                conversion_import("CONVERSION_IN", "fund-b", "acc-2", "conv-1"),
            ];
            if repeated {
                rows.extend_from_within(..);
            }
            let refused_count = rows.len();
            rows.extend([
                conversion_import("CONVERSION_OUT", "fund-a", "acc-2", "g-new"),
                conversion_import("CONVERSION_IN", "fund-c", "acc-2", "g-new"),
            ]);
            let checked = service.check_activities_import(rows).await.unwrap();
            assert!(
                checked[..refused_count]
                    .iter()
                    .all(|row| refused_as_pair(row) && !row.is_valid),
                "{checked:?}"
            );
            assert!(
                checked[refused_count..]
                    .iter()
                    .all(|row| row.is_valid && !flagged_conversion(row)),
                "{checked:?}"
            );

            let kept: Vec<ActivityImport> =
                checked.into_iter().filter(|row| row.is_valid).collect();
            let result = service.import_activities(kept).await.unwrap();
            assert!(result.summary.success, "{:?}", result.activities);
            assert_eq!(result.summary.imported, 2);
            assert_eq!(repository.get_activities().unwrap().len(), 4);
        }
    }

    /// Unresolved listings keep their exchange identity without creating assets
    /// during the check, including when the other asset is already resolved.
    #[tokio::test]
    async fn the_import_check_tells_new_assets_apart_by_exchange() {
        for (leaving_mic, arriving_mic, resolved_leaving) in [
            (Some("XNYS"), Some("XNAS"), false),
            (Some(" xnys "), Some("xnas"), false),
            (None, Some("XNAS"), false),
            (Some("XNYS"), None, false),
            (Some("XNYS"), Some("XNAS"), true),
        ] {
            let accounts = Arc::new(MockAccountService::new());
            accounts.add_account(create_test_account("acc-1", "USD"));
            let assets = Arc::new(MockAssetService::new());
            if resolved_leaving {
                assets.add_asset(create_test_asset_with_instrument(
                    "existing-acme",
                    "ACME",
                    leaving_mic,
                    Some(InstrumentType::Equity),
                    "USD",
                ));
            }
            let repository = Arc::new(MockActivityRepository::new());
            let fx = Arc::new(MockFxService::new());
            let service = ActivityService::new(
                repository.clone(),
                accounts,
                assets.clone(),
                fx.clone(),
                Arc::new(MockQuoteService),
            );
            let mut rows: Vec<ActivityImport> = [
                ("CONVERSION_OUT", leaving_mic),
                ("CONVERSION_IN", arriving_mic),
            ]
            .into_iter()
            .map(|(subtype, mic)| {
                let mut row = conversion_import(subtype, "ACME", "acc-1", "g-venues");
                row.asset_id = None;
                row.exchange_mic = mic.map(str::to_string);
                row.instrument_type = Some("EQUITY".into());
                row.quote_mode = Some("MANUAL".into());
                row
            })
            .collect();
            if resolved_leaving {
                rows[0].asset_id = Some("existing-acme".into());
            }

            let checked = service.check_activities_import(rows).await.unwrap();
            assert!(
                checked
                    .iter()
                    .all(|row| row.is_valid && !flagged_conversion(row)),
                "{checked:?}"
            );
            assert_eq!(
                assets.get_assets().unwrap().len(),
                usize::from(resolved_leaving)
            );
            assert!(repository.get_activities().unwrap().is_empty());
            assert!(fx.get_registered_pairs().is_empty());

            let result = service.import_activities(checked).await.unwrap();
            assert!(result.summary.success, "{:?}", result.activities);
            assert_eq!(result.summary.imported, 2);
            assert_eq!(
                result.summary.assets_created,
                if resolved_leaving { 1 } else { 2 }
            );
            let stored = repository.get_activities().unwrap();
            assert_ne!(stored[0].asset_id, stored[1].asset_id);
        }
    }

    /// Equivalent MIC spellings and an absent or blank MIC still name one listing.
    #[tokio::test]
    async fn the_import_check_keeps_equivalent_exchange_names_together() {
        let accounts = Arc::new(MockAccountService::new());
        accounts.add_account(create_test_account("acc-1", "USD"));
        let assets = Arc::new(MockAssetService::new());
        let repository = Arc::new(MockActivityRepository::new());
        let fx = Arc::new(MockFxService::new());
        let service = ActivityService::new(
            repository.clone(),
            accounts,
            assets.clone(),
            fx.clone(),
            Arc::new(MockQuoteService),
        );
        for (leaving_mic, arriving_mic) in [
            (Some("XNYS"), Some("XNYS")),
            (Some("XNYS"), Some(" xnys ")),
            (Some("CXE"), Some("BCXE")),
            (None, None),
            (None, Some("")),
            (None, Some(" \t ")),
            (Some(""), Some(" \t ")),
        ] {
            let rows = [
                ("CONVERSION_OUT", leaving_mic),
                ("CONVERSION_IN", arriving_mic),
            ]
            .into_iter()
            .map(|(subtype, mic)| {
                let mut row = conversion_import(subtype, "ACME", "acc-1", "g-one-venue");
                row.asset_id = None;
                row.exchange_mic = mic.map(str::to_string);
                row.instrument_type = Some("EQUITY".into());
                row.quote_mode = Some("MANUAL".into());
                row
            })
            .collect();
            let checked = service.check_activities_import(rows).await.unwrap();
            assert!(checked.iter().all(refused_as_pair), "{checked:?}");
        }
        assert!(assets.get_assets().unwrap().is_empty());
        assert!(repository.get_activities().unwrap().is_empty());
        assert!(fx.get_registered_pairs().is_empty());
    }

    /// A stored draft is a row of its group too.
    #[tokio::test]
    async fn the_import_check_counts_a_stored_draft_in_a_conversion_group() {
        let (service, _) = conversion_fixture();
        let draft = |id: &str, subtype: &str, asset: &str| {
            let mut row = conversion_row(id, subtype, asset, dec!(5));
            row.source_group_id = Some("g-draft".into());
            row.status = Some(ActivityStatus::Draft);
            row
        };
        let created = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![
                    draft("out", "CONVERSION_OUT", "fund-a"),
                    draft("in", "CONVERSION_IN", "fund-b"),
                ],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(created.errors.is_empty(), "{:?}", created.errors);

        let checked = service
            .check_activities_import(vec![
                conversion_import("CONVERSION_OUT", "fund-a", "acc-2", "g-draft"),
                conversion_import("CONVERSION_IN", "fund-b", "acc-2", "g-draft"),
            ])
            .await
            .unwrap();
        assert!(checked.iter().all(refused_as_pair), "{checked:?}");
    }

    /// Re-imported rows are duplicates the import skips, so their stored
    /// group is no refusal; forced, they would join it and are refused.
    #[tokio::test]
    async fn the_import_check_follows_the_import_on_a_reimported_conversion() {
        let (service, repository) = conversion_fixture();
        let rows = vec![
            conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-1"),
            conversion_import("CONVERSION_IN", "fund-b", "acc-1", "g-1"),
        ];
        let first = service.import_activities(rows.clone()).await.unwrap();
        assert_eq!(first.summary.imported, 2, "{:?}", first.activities);

        let checked = service.check_activities_import(rows.clone()).await.unwrap();
        assert!(
            checked
                .iter()
                .all(|row| row.is_valid && row.duplicate_of_id.is_some()),
            "{checked:?}"
        );

        let forced: Vec<ActivityImport> = rows
            .into_iter()
            .map(|mut row| {
                row.force_import = true;
                row
            })
            .collect();
        let checked = service
            .check_activities_import(forced.clone())
            .await
            .unwrap();
        assert!(checked.iter().all(refused_as_pair), "{checked:?}");
        let result = service.import_activities(forced).await.unwrap();
        assert!(!result.summary.success);
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    /// A conversion repeated in one file imports once: the check leaves the
    /// repeat to the import's duplicate rule rather than flagging the group.
    #[tokio::test]
    async fn the_import_check_leaves_a_conversion_repeated_in_the_file() {
        let (service, repository) = conversion_fixture();
        let pair = [
            conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-1"),
            conversion_import("CONVERSION_IN", "fund-b", "acc-1", "g-1"),
        ];
        let rows: Vec<ActivityImport> = pair.iter().chain(pair.iter()).cloned().collect();
        let checked = service.check_activities_import(rows).await.unwrap();
        assert!(
            !checked.iter().any(flagged_conversion),
            "{:?}",
            checked.iter().map(|row| &row.errors).collect::<Vec<_>>()
        );
        assert!(checked[2].duplicate_of_line_number.is_some());

        let result = service.import_activities(checked).await.unwrap();
        assert!(result.summary.success, "{:?}", result.activities);
        assert_eq!(result.summary.imported, 2);
        assert_eq!(result.summary.duplicates, 2);
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    /// A file can repair a stored lone row with just its missing counterpart,
    /// or with both rows: the stored one is skipped as a duplicate.
    #[tokio::test]
    async fn the_import_check_allows_a_new_row_to_repair_a_stored_conversion() {
        for include_duplicate in [true, false] {
            let (service, repository) = conversion_fixture();
            let mut stored = create_stored_activity("legacy-out", "acc-1", Some("fund-a"));
            stored.activity_type = "ADJUSTMENT".into();
            stored.subtype = Some("CONVERSION_OUT".into());
            stored.source_group_id = Some("g-repair".into());
            stored.activity_date = parse_test_activity_datetime("2026-02-03");
            stored.quantity = Some(dec!(5));
            stored.unit_price = None;
            stored.amount = None;
            stored.idempotency_key = Some(crate::activities::compute_activity_idempotency_key(
                &stored, None,
            ));
            repository.add_activity(stored);

            let mut rows = vec![conversion_import(
                "CONVERSION_IN",
                "fund-b",
                "acc-1",
                "g-repair",
            )];
            if include_duplicate {
                rows.insert(
                    0,
                    conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-repair"),
                );
            }
            let checked = service.check_activities_import(rows).await.unwrap();
            if include_duplicate {
                assert_eq!(checked[0].duplicate_of_id.as_deref(), Some("legacy-out"));
            }
            assert!(
                checked
                    .iter()
                    .all(|row| row.is_valid && !flagged_conversion(row)),
                "{checked:?}"
            );
            let result = service.import_activities(checked).await.unwrap();
            assert!(result.summary.success, "{:?}", result.activities);
            assert_eq!(result.summary.imported, 1);
            assert_eq!(result.summary.duplicates, u32::from(include_duplicate));
            assert_eq!(repository.get_activities().unwrap().len(), 2);
        }
    }

    /// A duplicate marker left by an earlier check is recomputed, not trusted.
    #[tokio::test]
    async fn the_import_check_recomputes_stale_conversion_duplicate_markers() {
        for stored_marker in [false, true] {
            let (service, repository) = conversion_fixture();
            let mut row = conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-lone");
            if stored_marker {
                row.duplicate_of_id = Some("no-longer-a-duplicate".into());
            } else {
                row.duplicate_of_line_number = Some(1);
            }
            let checked = service
                .check_activities_import(vec![row.clone()])
                .await
                .unwrap();
            assert!(refused_as_pair(&checked[0]), "{checked:?}");
            assert!(checked[0].duplicate_of_id.is_none());
            assert!(checked[0].duplicate_of_line_number.is_none());

            let result = service.import_activities(vec![row]).await.unwrap();
            assert!(!result.summary.success);
            assert!(refused_as_pair(&result.activities[0]));
            assert!(repository.get_activities().unwrap().is_empty());
        }
    }

    /// Rows the caller leaves out for other errors are not rows of a
    /// conversion: their other row is flagged, and a pair they would have
    /// joined is not.
    #[tokio::test]
    async fn the_import_check_pairs_only_conversion_rows_without_other_errors() {
        for invalid_case in ["missing-account", "unknown-account", "row-error"] {
            let (service, _) = conversion_fixture();
            let invalidate = |mut row: ActivityImport| {
                match invalid_case {
                    "missing-account" => row.account_id = None,
                    "unknown-account" => row.account_id = Some("not-an-account".into()),
                    _ => {
                        row.is_valid = false;
                        row.errors = Some(HashMap::from([(
                            "quantity".into(),
                            vec!["Unresolved quantity from the review step".into()],
                        )]));
                    }
                }
                row
            };
            let checked = service
                .check_activities_import(vec![
                    conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-broken"),
                    invalidate(conversion_import(
                        "CONVERSION_IN",
                        "fund-b",
                        "acc-1",
                        "g-broken",
                    )),
                    conversion_import("CONVERSION_OUT", "fund-a", "acc-1", "g-whole"),
                    conversion_import("CONVERSION_IN", "fund-b", "acc-1", "g-whole"),
                    invalidate(conversion_import(
                        "CONVERSION_OUT",
                        "fund-c",
                        "acc-1",
                        "g-whole",
                    )),
                ])
                .await
                .unwrap();
            assert!(refused_as_pair(&checked[0]), "{invalid_case}: {checked:?}");
            for index in [1, 4] {
                assert!(checked[index]
                    .errors
                    .as_ref()
                    .is_some_and(|errors| !errors.is_empty()));
                assert!(
                    !flagged_conversion(&checked[index]),
                    "{invalid_case}: {checked:?}"
                );
            }
            for index in [2, 3] {
                assert!(checked[index].is_valid, "{invalid_case}: {checked:?}");
                assert!(
                    !flagged_conversion(&checked[index]),
                    "{invalid_case}: {checked:?}"
                );
            }
        }
    }

    /// An imported conversion the write check refuses fails the import as a
    /// validation error does, on its own rows; another conversion in the
    /// file is not blamed.
    #[tokio::test]
    async fn an_import_refused_by_the_conversion_check_reports_its_rows() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;
        let row = |subtype: &str, asset: &str, group: &str| -> ActivityImport {
            serde_json::from_value(json!({
                "date": "2026-02-04", "symbol": asset, "assetId": asset, "quoteCcy": "USD",
                "activityType": "ADJUSTMENT", "subtype": subtype, "quantity": "5",
                "currency": "USD", "accountId": "acc-1", "sourceGroupId": group,
                "isDraft": false, "isValid": true
            }))
            .unwrap()
        };
        // "conv-1" is the stored conversion's group: these two would join it.
        let result = service
            .import_activities(vec![
                row("CONVERSION_OUT", "fund-a", "g-ok"),
                row("CONVERSION_IN", "fund-c", "g-ok"),
                row("CONVERSION_OUT", "fund-b", "conv-1"),
                row("CONVERSION_IN", "fund-c", "conv-1"),
            ])
            .await
            .expect("a refusal is a result, not an error");
        assert!(!result.summary.success);
        assert_eq!(result.summary.imported, 0);
        let refused = |row: &ActivityImport| {
            row.errors.as_ref().is_some_and(|errors| {
                errors
                    .values()
                    .flatten()
                    .any(|message| message.contains("written as a pair"))
            })
        };
        let flags: Vec<bool> = result.activities.iter().map(refused).collect();
        assert_eq!(flags, vec![false, false, true, true]);
        assert_eq!(repository.get_activities().unwrap().len(), 2);
    }

    /// The same chain imported: no row reads as another's duplicate, and a
    /// second import of the file finds all four already there.
    #[tokio::test]
    async fn a_chain_of_conversions_imports_once() {
        let (service, repository) = conversion_fixture();
        let row = |subtype: &str, asset: &str, quantity: &str, group: &str| -> ActivityImport {
            serde_json::from_value(json!({
                "date": "2026-02-03", "symbol": asset, "assetId": asset, "quoteCcy": "USD",
                "activityType": "ADJUSTMENT", "subtype": subtype, "quantity": quantity,
                "currency": "USD", "accountId": "acc-1", "sourceGroupId": group,
                "isDraft": false, "isValid": true
            }))
            .unwrap()
        };
        let rows = vec![
            row("CONVERSION_OUT", "fund-a", "25", "g-ab"),
            row("CONVERSION_IN", "fund-b", "40", "g-ab"),
            row("CONVERSION_OUT", "fund-b", "40", "g-bc"),
            row("CONVERSION_IN", "fund-c", "10", "g-bc"),
        ];

        let first = service.import_activities(rows.clone()).await.unwrap();
        assert_eq!(first.summary.imported, 4, "{:?}", first.activities);
        assert_eq!(repository.get_activities().unwrap().len(), 4);

        let again = service.import_activities(rows).await.unwrap();
        assert_eq!(again.summary.imported, 0, "{:?}", again.activities);
        assert_eq!(repository.get_activities().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn an_edit_that_keeps_the_time_keeps_the_conversion_in_place() {
        let (service, repository) = conversion_fixture();
        let mut leaving = conversion_row("out", "CONVERSION_OUT", "fund-a", dec!(25));
        leaving.activity_date = "2026-02-03T10:00:00Z".into();
        let mut arriving = conversion_row("in", "CONVERSION_IN", "fund-b", dec!(40));
        arriving.activity_date = "2026-02-03T12:00:00Z".into();
        let created = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![leaving, arriving],
                updates: vec![],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(created.errors.is_empty(), "{:?}", created.errors);
        let at = |id: &str| {
            repository
                .get_activity(id)
                .unwrap()
                .activity_date
                .to_rfc3339()
        };

        // A sale at 11:00 would read the conversion as folded at 10:00.
        let mut notes = conversion_update("in", "acc-1");
        notes.activity_date = "2026-02-03T12:00:00Z".into();
        notes.notes = Some(Some("switch".into()));
        service.update_activity(notes).await.unwrap();
        assert_eq!(at("out"), "2026-02-03T10:00:00+00:00");
        assert_eq!(at("in"), "2026-02-03T12:00:00+00:00");
        assert_eq!(
            repository.get_activity("out").unwrap().notes.as_deref(),
            Some("switch")
        );

        // Moving a row moves the other with it.
        let mut moved = conversion_update("in", "acc-1");
        moved.activity_date = "2026-02-03T09:00:00Z".into();
        service.update_activity(moved).await.unwrap();
        assert_eq!(at("out"), "2026-02-03T09:00:00+00:00");
        assert_eq!(at("in"), "2026-02-03T09:00:00+00:00");
    }

    #[tokio::test]
    async fn an_edit_cannot_make_a_conversion_in_a_larger_group() {
        let (service, repository) = conversion_fixture();
        for (id, asset) in [("adj-a", "fund-a"), ("adj-b", "fund-b")] {
            let mut row = conversion_row(id, "", asset, dec!(5));
            row.subtype = None;
            row.source_group_id = Some("g-x".into());
            service.create_activity(row).await.unwrap();
        }
        let mut stray = conversion_row("stray", "", "fund-a", dec!(1));
        stray.activity_type = "BUY".into();
        stray.subtype = None;
        stray.unit_price = Some(dec!(10));
        stray.amount = Some(dec!(10));
        stray.status = Some(ActivityStatus::Draft);
        stray.source_group_id = Some("g-x".into());
        service.create_activity(stray).await.unwrap();

        // The two posted rows would pair, but the draft shares their group.
        let to_conversion = |id: &str, subtype: &str| {
            let mut update = conversion_update(id, "acc-1");
            update.subtype = Some(subtype.into());
            update
        };
        let result = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![
                    to_conversion("adj-a", "CONVERSION_OUT"),
                    to_conversion("adj-b", "CONVERSION_IN"),
                ],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!result.errors.is_empty());
        assert_eq!(repository.get_activity("adj-a").unwrap().subtype, None);
    }

    #[tokio::test]
    async fn a_conversion_row_with_a_padded_type_must_pair() {
        let (service, repository) = conversion_fixture();
        let mut lone = conversion_row("out", "CONVERSION_OUT", "fund-a", dec!(25));
        lone.activity_type = " ADJUSTMENT ".into();
        lone.source_group_id = None;
        let error = service.create_activity(lone).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");
        assert!(repository.get_activities().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_archived_account_conversion_edit_is_checked() {
        let (service, repository) = conversion_fixture();
        create_conversion(&service).await;
        repository.archive_account("acc-1");

        let one_asset = || {
            let mut update = conversion_update("in", "acc-1");
            update.asset = Some(AssetResolutionInput {
                id: Some("fund-a".into()),
                ..Default::default()
            });
            update
        };
        let error = service.update_activity(one_asset()).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");

        let bulk = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![one_asset()],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!bulk.errors.is_empty());
        assert_eq!(
            repository.get_activity("in").unwrap().asset_id.as_deref(),
            Some("fund-b")
        );
    }

    #[tokio::test]
    async fn an_edit_that_makes_a_conversion_row_must_pair() {
        let (service, repository) = conversion_fixture();
        let mut adjustment = conversion_row("adj", "", "fund-a", dec!(5));
        adjustment.subtype = None;
        adjustment.source_group_id = None;
        service.create_activity(adjustment).await.unwrap();

        let to_conversion = || {
            let mut update = conversion_update("adj", "acc-1");
            update.subtype = Some("CONVERSION_OUT".into());
            update
        };
        let error = service.update_activity(to_conversion()).await.unwrap_err();
        assert!(error.to_string().contains("written as a pair"), "{error}");

        let bulk = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![],
                updates: vec![to_conversion()],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(!bulk.errors.is_empty());
        assert_eq!(repository.get_activity("adj").unwrap().subtype, None);
    }

    // --- Fee and tax lines (metadata.charges) ---

    fn charges_import_row(
        currency: &str,
        fee: Decimal,
        tax: Decimal,
        charges: serde_json::Value,
    ) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: Some("charges-import".to_string()),
            account_id: "acc-1".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("SEC:AZN:XLON".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(dec!(10)),
            unit_price: Some(dec!(14082)),
            currency: currency.to_string(),
            fee: Some(fee),
            tax: Some(tax),
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: Some(json!({ "charges": charges }).to_string()),
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }
    }

    async fn prepare_charges_import(row: NewActivity) -> PrepareActivitiesResult {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let account = create_test_account("acc-1", "GBP");
        account_service.add_account(account.clone());
        asset_service.add_asset(create_test_asset("SEC:AZN:XLON", "GBp"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        activity_service
            .prepare_activities_for_import(vec![row], &account)
            .await
            .expect("import preparation should run")
    }

    fn stored_charges(metadata: Option<&str>) -> serde_json::Value {
        let metadata: serde_json::Value =
            serde_json::from_str(metadata.expect("metadata should be stored"))
                .expect("metadata should be JSON");
        metadata["charges"].clone()
    }

    #[tokio::test]
    async fn test_import_converts_pence_charge_lines_with_the_totals() {
        let result = prepare_charges_import(charges_import_row(
            "GBp",
            dec!(999),
            dec!(150),
            json!([
                { "category": "fee", "label": " Commission ", "amount": 800 },
                { "category": "fee", "label": "Exchange fee", "amount": "199" },
                { "category": "tax", "label": "Stamp duty", "amount": 150 },
            ]),
        ))
        .await;

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let prepared = &result.prepared[0].activity;
        assert_eq!(prepared.fee, Some(dec!(9.99)));
        assert_eq!(prepared.tax, Some(dec!(1.50)));
        let charges = stored_charges(prepared.metadata.as_deref());
        assert_eq!(
            charges,
            json!([
                { "category": "fee", "label": "Commission", "amount": "8.00" },
                { "category": "fee", "label": "Exchange fee", "amount": "1.99" },
                { "category": "tax", "label": "Stamp duty", "amount": "1.50" },
            ])
        );
    }

    #[tokio::test]
    async fn test_sync_charge_lines_preserve_totals_and_other_metadata() {
        let valid = json!([
            {"category": "fee", "label": "Commission", "amount": "500"},
            {"category": "tax", "label": "Tax", "amount": "200"},
        ]);
        let invalid = json!([{"category": "fee", "label": "Wrong", "amount": "600"}]);
        for charges in [Some(valid.clone()), Some(invalid), None] {
            let (service, _) = service_with_stored_charges("GBp");
            let mut row = charges_import_row("GBp", dec!(-500), dec!(-200), json!([]));
            row.account_id = "acc-usd".into();
            row.asset = Some(AssetResolutionInput {
                id: Some("asset-1".into()),
                ..Default::default()
            });
            let mut metadata = json!({"other": "preserved"});
            if let Some(lines) = &charges {
                metadata["charges"] = lines.clone();
            }
            row.metadata = Some(metadata.to_string());
            let result = service
                .prepare_activities_for_sync(vec![row], &create_test_account("acc-usd", "USD"))
                .await
                .unwrap();
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            assert_eq!(result.prepared.len(), 1);
            let prepared = &result.prepared[0].activity;
            assert_eq!(prepared.currency, "GBP");
            assert_eq!(prepared.fee, Some(dec!(5)));
            assert_eq!(prepared.tax, Some(dec!(2)));
            let metadata: serde_json::Value =
                serde_json::from_str(prepared.metadata.as_deref().unwrap()).unwrap();
            assert_eq!(metadata["other"], "preserved");
            if charges.as_ref() == Some(&valid) {
                assert_eq!(metadata["charges"][0]["amount"], "5.00");
                assert_eq!(metadata["charges"][1]["amount"], "2.00");
            } else {
                assert!(metadata.get("charges").is_none());
            }
        }
    }

    #[tokio::test]
    async fn test_import_rejects_charge_lines_that_miss_a_total() {
        // The lines cover the fee but say nothing about the tax.
        let result = prepare_charges_import(charges_import_row(
            "GBP",
            dec!(5),
            dec!(2),
            json!([{ "category": "fee", "label": "Commission", "amount": 5 }]),
        ))
        .await;

        assert!(result.prepared.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(
            result.errors[0]
                .1
                .contains("Tax lines must add up to the tax total"),
            "{:?}",
            result.errors
        );
    }

    #[tokio::test]
    async fn test_import_rejects_unlabelled_charge_lines() {
        let result = prepare_charges_import(charges_import_row(
            "GBP",
            dec!(5),
            dec!(0),
            json!([{ "category": "fee", "label": "  ", "amount": 5 }]),
        ))
        .await;

        assert!(result.prepared.is_empty());
        assert!(
            result.errors[0].1.contains("needs a label"),
            "{:?}",
            result.errors
        );
    }

    fn service_with_stored_charges(
        currency: &str,
    ) -> (ActivityService, Arc<MockActivityRepository>) {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        asset_service.add_asset(create_test_asset("asset-1", currency));
        let mut existing = create_stored_activity("activity-charges", "acc-usd", Some("asset-1"));
        existing.currency = crate::fx::currency::normalize_currency_code(currency).to_string();
        existing.amount = Some(dec!(107));
        existing.fee = Some(dec!(5));
        existing.tax = Some(dec!(2));
        existing.metadata = Some(json!({
            "contract_multiplier": 1,
            "charges": [
                { "category": "fee", "label": "Commission", "amount": "5" },
                { "category": "tax", "label": "Stamp duty", "amount": "2" },
            ],
        }));
        activity_repository.add_activity(existing);
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, activity_repository)
    }

    fn charges_update(
        fee: Option<Option<Decimal>>,
        metadata: Option<serde_json::Value>,
    ) -> ActivityUpdate {
        ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            split_review: None,
            id: "activity-charges".to_string(),
            account_id: "acc-usd".to_string(),
            asset: Some(AssetResolutionInput {
                id: Some("asset-1".to_string()),
                ..Default::default()
            }),
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: metadata.map(|metadata| metadata.to_string()),
        }
    }

    #[tokio::test]
    async fn test_update_keeps_charge_lines_when_totals_are_unchanged() {
        let (service, _) = service_with_stored_charges("USD");
        let updated = service
            .update_activity(charges_update(Some(Some(dec!(5))), None))
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert_eq!(metadata["charges"][0]["label"], "Commission");
    }

    #[tokio::test]
    async fn test_update_drops_charge_lines_when_a_total_changes_without_them() {
        let (service, _) = service_with_stored_charges("USD");
        let updated = service
            .update_activity(charges_update(Some(Some(dec!(6))), None))
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert!(metadata.get("charges").is_none(), "{metadata}");
        assert_eq!(metadata["contract_multiplier"], 1, "other keys survive");
    }

    #[tokio::test]
    async fn test_update_resending_the_stored_lines_with_a_new_total_drops_them() {
        // The activity grid sends the whole stored blob back with its edit.
        let (service, repository) = service_with_stored_charges("USD");
        let stored = repository
            .get_activity("activity-charges")
            .unwrap()
            .metadata;
        let updated = service
            .update_activity(charges_update(Some(Some(dec!(6))), stored))
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert!(metadata.get("charges").is_none(), "{metadata}");
    }

    #[tokio::test]
    async fn test_update_stores_new_charge_lines_that_add_up() {
        let (service, _) = service_with_stored_charges("USD");
        let updated = service
            .update_activity(charges_update(
                Some(Some(dec!(6))),
                Some(json!({ "charges": [
                    { "category": "fee", "label": "Commission", "amount": 4 },
                    { "category": "fee", "label": "Exchange fee", "amount": 2 },
                    { "category": "tax", "label": "Stamp duty", "amount": 2 },
                ] })),
            ))
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert_eq!(metadata["charges"][1]["label"], "Exchange fee");
        assert_eq!(metadata["charges"][1]["amount"], "2");
        assert_eq!(metadata["contract_multiplier"], 1);
    }

    #[tokio::test]
    async fn test_update_rejects_new_charge_lines_that_miss_the_stored_tax() {
        // The update leaves the stored tax of 2 in place.
        let (service, repository) = service_with_stored_charges("USD");
        let error = service
            .update_activity(charges_update(
                None,
                Some(json!({ "charges": [
                    { "category": "fee", "label": "Commission", "amount": 5 },
                ] })),
            ))
            .await
            .expect_err("lines must add up to the totals");

        assert!(
            error
                .to_string()
                .contains("Tax lines must add up to the tax total"),
            "{error}"
        );
        let stored = repository.get_activity("activity-charges").unwrap();
        assert_eq!(
            stored.metadata.unwrap()["charges"][1]["label"],
            "Stamp duty"
        );
    }

    #[tokio::test]
    async fn test_update_with_null_charges_removes_them() {
        let (service, _) = service_with_stored_charges("USD");
        let updated = service
            .update_activity(charges_update(None, Some(json!({ "charges": null }))))
            .await
            .expect("update should succeed");

        let metadata = updated.metadata.expect("metadata should be stored");
        assert!(metadata.get("charges").is_none(), "{metadata}");
    }

    #[tokio::test]
    async fn test_update_reconciles_lines_after_resolving_minor_currency() {
        for (minor, major, multiplier) in [
            ("GBp", "GBP", dec!(100)),
            ("ZAc", "ZAR", dec!(100)),
            ("ILA", "ILS", dec!(100)),
            ("USX", "USD", dec!(100)),
            ("KWF", "KWD", dec!(1000)),
        ] {
            for fee in [dec!(5), dec!(5) * multiplier] {
                let (service, repository) = service_with_stored_charges(minor);
                let mut update = charges_update(Some(Some(fee)), None);
                update.currency.clear();
                let preview = service.preview_activity_update(update.clone()).unwrap();
                let expected_fee = fee / multiplier;
                assert_eq!(preview.activity.update.fee, Some(Some(expected_fee)));
                let drops_lines = expected_fee != dec!(5);
                if drops_lines {
                    assert!(stored_charges(preview.activity.update.metadata.as_deref()).is_null());
                } else {
                    assert!(preview.activity.update.metadata.is_none());
                }
                assert!(repository
                    .get_activity("activity-charges")
                    .unwrap()
                    .metadata
                    .unwrap()
                    .get("charges")
                    .is_some());
                let saved = service.update_activity(update).await.unwrap();
                assert_eq!(saved.currency, major);
                assert_eq!(saved.fee, Some(expected_fee));
                assert_eq!(
                    saved.metadata.unwrap().get("charges").is_none(),
                    drops_lines
                );
            }
        }
    }

    #[tokio::test]
    async fn test_update_converts_new_minor_lines_with_omitted_fee() {
        for (minor, multiplier) in [
            ("GBp", dec!(100)),
            ("ZAc", dec!(100)),
            ("ILA", dec!(100)),
            ("USX", dec!(100)),
            ("KWF", dec!(1000)),
        ] {
            for currency in ["", minor] {
                let (service, _) = service_with_stored_charges(minor);
                let mut update = charges_update(
                    None,
                    Some(json!({ "charges": [
                    { "category": "fee", "label": "New fee", "amount": (dec!(5) * multiplier).to_string() },
                    { "category": "tax", "label": "New tax", "amount": (dec!(2) * multiplier).to_string() },
                ] })),
                );
                update.currency = currency.to_string();
                let preview = service.preview_activity_update(update.clone()).unwrap();
                let expected = stored_charges(preview.activity.update.metadata.as_deref());
                assert_eq!(
                    expected[0]["amount"]
                        .as_str()
                        .unwrap()
                        .parse::<Decimal>()
                        .unwrap(),
                    dec!(5)
                );
                let saved = service.update_activity(update).await.unwrap();
                assert_eq!(saved.fee, Some(dec!(5)));
                assert_eq!(saved.tax, Some(dec!(2)));
                assert_eq!(saved.metadata.unwrap()["charges"], expected);
            }
        }
    }

    #[tokio::test]
    async fn test_update_clears_empty_charge_lists_without_currency_or_existing_lines() {
        for clear in [serde_json::Value::Null, json!([])] {
            for had_lines in [false, true] {
                let (service, repository) = service_with_stored_charges("USD");
                if !had_lines {
                    repository.activities.lock().unwrap()[0].metadata =
                        Some(json!({"other": true}));
                }
                let mut update = charges_update(None, Some(json!({"charges": clear})));
                update.currency.clear();
                let preview = service.preview_activity_update(update.clone()).unwrap();
                assert!(stored_charges(preview.activity.update.metadata.as_deref()).is_null());
                let saved = service.update_activity(update).await.unwrap();
                assert!(saved.metadata.unwrap().get("charges").is_none());
            }
        }
    }

    #[tokio::test]
    async fn test_bulk_charge_validation_is_atomic_and_normalizes_create_and_update() {
        let (service, repository) = service_with_stored_charges("GBp");
        let mut create = charges_import_row(
            "GBp",
            dec!(500),
            dec!(200),
            json!([
                {"category": "fee", "label": "Commission", "amount": "500"},
                {"category": "tax", "label": "Tax", "amount": "200"},
            ]),
        );
        create.account_id = "acc-usd".into();
        create.asset = Some(AssetResolutionInput {
            id: Some("asset-1".into()),
            ..Default::default()
        });
        let invalid = charges_update(
            None,
            Some(json!({"charges": [
                {"category": "fee", "label": "Wrong", "amount": "6"},
            ]})),
        );
        let before = stored_snapshot(&repository);
        let rejected = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![create.clone()],
                updates: vec![invalid],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert_eq!(rejected.errors.len(), 1);
        assert_eq!(stored_snapshot(&repository), before);
        let mut update = charges_update(Some(Some(dec!(6))), None);
        update.currency.clear();
        let saved = service
            .bulk_mutate_activities(ActivityBulkMutationRequest {
                creates: vec![create],
                updates: vec![update],
                delete_ids: vec![],
            })
            .await
            .unwrap();
        assert!(saved.errors.is_empty(), "{:?}", saved.errors);
        assert_eq!(saved.created[0].fee, Some(dec!(5)));
        assert_eq!(
            saved.created[0].metadata.as_ref().unwrap()["charges"][0]["amount"],
            "5.00"
        );
        assert_eq!(saved.updated[0].fee, Some(dec!(0.06)));
        assert!(saved.updated[0]
            .metadata
            .as_ref()
            .unwrap()
            .get("charges")
            .is_none());
    }

    #[tokio::test]
    async fn test_transfer_pair_charge_edits_preserve_counterpart_lines_in_preview_and_save() {
        for bulk in [false, true] {
            let repository = Arc::new(MockActivityRepository::new());
            seed_internal_cash_transfer_pair(&repository, "charged-pair");
            for activity in repository.activities.lock().unwrap().iter_mut() {
                activity.fee = Some(dec!(5));
                activity.metadata.as_mut().unwrap()["charges"] = json!([
                    {"category": "fee", "label": activity.id.clone(), "amount": "5"},
                ]);
            }
            let service = preview_test_service(repository.clone(), Arc::new(MockFxService::new()));
            let mut update = create_test_activity_update("pair-out", "acc-a", None, "USD");
            update.activity_type = "TRANSFER_OUT".into();
            update.quantity = None;
            update.unit_price = None;
            update.fee = Some(Some(dec!(6)));
            update.tax = None;
            update.amount = Some(Some(dec!(150)));
            let before = stored_snapshot(&repository);
            let preview = service.preview_activity_update(update.clone()).unwrap();
            assert!(stored_charges(preview.activity.update.metadata.as_deref()).is_null());
            let linked = preview.linked.unwrap();
            assert!(linked.update.metadata.is_none());
            assert_eq!(
                linked.existing.metadata.unwrap()["charges"][0]["label"],
                "pair-in"
            );
            assert_eq!(stored_snapshot(&repository), before);
            if bulk {
                let saved = service
                    .bulk_mutate_activities(ActivityBulkMutationRequest {
                        creates: vec![],
                        updates: vec![update],
                        delete_ids: vec![],
                    })
                    .await
                    .unwrap();
                assert!(saved.errors.is_empty(), "{:?}", saved.errors);
                assert_eq!(saved.updated.len(), 2);
            } else {
                service.update_activity(update).await.unwrap();
            }
            let primary = repository.get_activity("pair-out").unwrap();
            let counterpart = repository.get_activity("pair-in").unwrap();
            assert!(primary.metadata.unwrap().get("charges").is_none());
            assert_eq!(
                counterpart.metadata.unwrap()["charges"][0]["label"],
                "pair-in"
            );
            assert_eq!(counterpart.fee, Some(dec!(5)));
            assert_eq!(counterpart.amount, Some(dec!(150)));
        }
    }

    #[tokio::test]
    async fn test_import_check_and_apply_agree_on_minor_charge_precision() {
        for minor in ["GBp", "ZAc", "ILA", "USX", "KWF"] {
            for inferred in [false, true] {
                for fee in [dec!(1), dec!(0.0000000000000000000000000001)] {
                    let (service, _) = service_with_stored_charges(minor);
                    let mut row = create_test_card_import("WITHDRAWAL", "", None);
                    row.account_id = Some("acc-usd".to_string());
                    row.currency = minor.to_string();
                    if inferred {
                        row.activity_type = "BUY".to_string();
                        row.asset_id = Some("asset-1".to_string());
                        row.quantity = Some(dec!(1));
                        row.unit_price = Some(dec!(100));
                        row.currency.clear();
                    }
                    row.fee = Some(fee);
                    row.charges = Some(vec![ActivityCharge {
                        category: ActivityChargeCategory::Fee,
                        label: "Commission".to_string(),
                        amount: fee,
                    }]);
                    let checked = service
                        .check_activities_import(vec![row])
                        .await
                        .unwrap()
                        .remove(0);
                    assert_eq!(checked.currency, minor);
                    let valid = fee == dec!(1);
                    assert_eq!(
                        checked.is_valid, valid,
                        "{minor}, inferred={inferred}: {:?}",
                        checked.errors
                    );
                    if !valid {
                        assert!(checked.errors.as_ref().unwrap().contains_key("charges"));
                    }
                    let applied = service
                        .prepare_activities_for_import(
                            vec![checked.into()],
                            &create_test_account("acc-usd", "USD"),
                        )
                        .await
                        .unwrap();
                    assert_eq!(
                        applied.errors.is_empty(),
                        valid,
                        "{minor}: {:?}",
                        applied.errors
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn test_import_check_flags_charge_lines_that_miss_a_total() {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-usd", "USD"));
        let service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let row = |fee: Decimal| {
            let mut row = create_test_card_import("WITHDRAWAL", "", None);
            row.account_id = Some("acc-usd".to_string());
            row.fee = Some(fee);
            row.charges = Some(vec![ActivityCharge {
                category: ActivityChargeCategory::Fee,
                label: "Wire fee".to_string(),
                amount: dec!(1.5),
            }]);
            row
        };

        let result = service
            .check_activities_import(vec![row(dec!(1.5)), row(dec!(2))])
            .await
            .expect("import check should succeed");

        assert!(result[0].is_valid, "{:?}", result[0].errors);
        assert!(!result[1].is_valid);
        assert!(
            result[1]
                .errors
                .as_ref()
                .and_then(|errors| errors.get("charges"))
                .is_some_and(
                    |messages| messages[0].contains("Fee lines must add up to the fee total")
                )
        );
    }

    #[tokio::test]
    async fn test_create_converts_pence_charge_lines_and_rejects_a_mismatch() {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        account_service.add_account(create_test_account("acc-1", "GBP"));
        asset_service.add_asset(create_test_asset("SEC:AZN:XLON", "GBp"));
        let activity_service = ActivityService::new(
            Arc::new(MockActivityRepository::new()),
            account_service,
            asset_service,
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        let row = |id: &str, fee: Decimal| {
            let mut row = charges_import_row(
                "GBp",
                fee,
                dec!(704),
                json!([
                    { "category": "fee", "label": "Commission", "amount": 999 },
                    { "category": "tax", "label": "Stamp duty", "amount": 704 },
                ]),
            );
            row.id = Some(id.to_string());
            row
        };

        let created = activity_service
            .create_activity(row("charges-create", dec!(999)))
            .await
            .expect("lines that add up should be stored");
        assert_eq!(created.fee, Some(dec!(9.99)));
        assert_eq!(
            created.metadata.expect("metadata should be stored")["charges"],
            json!([
                { "category": "fee", "label": "Commission", "amount": "9.99" },
                { "category": "tax", "label": "Stamp duty", "amount": "7.04" },
            ])
        );

        let error = activity_service
            .create_activity(row("charges-mismatch", dec!(1000)))
            .await
            .expect_err("lines must add up to the fee");
        assert!(
            error
                .to_string()
                .contains("Fee lines must add up to the fee total"),
            "{error}"
        );
    }

    // ── Alternative assets count toward net worth, never in an account ──────

    fn alternative_assets_service() -> (
        ActivityService,
        Arc<MockAssetService>,
        Arc<MockActivityRepository>,
        Arc<RecordingQuoteService>,
    ) {
        let account_service = Arc::new(MockAccountService::new());
        let asset_service = Arc::new(MockAssetService::new());
        let activity_repository = Arc::new(MockActivityRepository::new());
        account_service.add_account(create_test_account("acc-1", "USD"));
        let mut barn = create_test_asset("barn", "USD");
        barn.kind = AssetKind::Property;
        barn.display_code = Some("BARN".to_string());
        barn.name = Some("Old Barn".to_string());
        asset_service.add_asset(barn);
        let quote_service = Arc::new(RecordingQuoteService::default());
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            asset_service.clone(),
            Arc::new(MockFxService::new()),
            quote_service.clone(),
        );
        (service, asset_service, activity_repository, quote_service)
    }

    fn transfer_in(asset: AssetResolutionInput) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-1".to_string(),
            asset: Some(asset),
            activity_type: "TRANSFER_IN".to_string(),
            subtype: None,
            activity_date: "2026-10-02".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(400000)),
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }
    }

    fn manual_asset(symbol: &str, kind: &str) -> AssetResolutionInput {
        AssetResolutionInput {
            symbol: Some(symbol.to_string()),
            kind: Some(kind.to_string()),
            name: Some(symbol.to_string()),
            quote_mode: Some("MANUAL".to_string()),
            quote_ccy: Some("USD".to_string()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn an_account_refuses_alternative_assets_and_takes_custom_investments() {
        let (service, asset_service, activity_repository, quote_service) =
            alternative_assets_service();

        // An existing property, picked by ID, and a new asset named as one.
        for asset in [
            AssetResolutionInput {
                id: Some("barn".to_string()),
                ..Default::default()
            },
            manual_asset("COTTAGE", "PROPERTY"),
        ] {
            let refused = service
                .create_activity(transfer_in(asset))
                .await
                .expect_err("an alternative asset is refused");
            assert!(
                refused
                    .to_string()
                    .contains(crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT),
                "{refused}"
            );
        }
        assert!(activity_repository.get_activities().unwrap().is_empty());
        assert!(quote_service.updated_quotes().is_empty(), "nothing priced");
        assert!(
            asset_service
                .assets
                .lock()
                .unwrap()
                .iter()
                .all(|asset| asset.display_code.as_deref() != Some("COTTAGE")),
            "no property created"
        );

        // A custom asset an account holds is an investment.
        let created = service
            .create_activity(transfer_in(manual_asset("PRIVCO", "OTHER")))
            .await
            .expect("a custom investment is taken");
        let asset_id = created.asset_id.expect("linked asset");
        let kind = asset_service
            .assets
            .lock()
            .unwrap()
            .iter()
            .find(|asset| asset.id == asset_id)
            .map(|asset| asset.kind.clone());
        assert_eq!(kind, Some(AssetKind::Investment));
    }

    #[tokio::test]
    async fn an_activity_that_holds_an_alternative_asset_cannot_be_saved_again() {
        let (service, _, activity_repository, _) = alternative_assets_service();
        activity_repository.add_activity(create_stored_activity("old", "acc-1", Some("barn")));

        let refused = service
            .update_activity(create_test_activity_update(
                "old",
                "acc-1",
                Some(AssetResolutionInput {
                    id: Some("barn".to_string()),
                    ..Default::default()
                }),
                "USD",
            ))
            .await
            .expect_err("saving it again is refused");
        assert!(
            refused
                .to_string()
                .contains(crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT),
            "{refused}"
        );
    }

    fn alternative_import_row(asset_id: Option<&str>, symbol: &str) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: None,
            id: None,
            date: "2026-10-02".to_string(),
            symbol: symbol.to_string(),
            activity_type: "BUY".to_string(),
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(400000)),
            currency: "USD".to_string(),
            fee: Some(dec!(0)),
            tax: None,
            amount: Some(dec!(400000)),
            comment: None,
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: Some("EQUITY".to_string()),
            quote_mode: Some("MANUAL".to_string()),
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(1),
            fx_rate: None,
            subtype: None,
            asset_id: asset_id.map(str::to_string),
            isin: None,
            force_import: false,
            is_external: None,
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    #[tokio::test]
    async fn import_review_and_import_refuse_an_alternative_asset() {
        let (service, _, activity_repository, _) = alternative_assets_service();

        let reviewed = service
            .check_activities_import(vec![alternative_import_row(Some("barn"), "BARN")])
            .await
            .expect("review runs");
        assert!(!reviewed[0].is_valid);
        let errors = reviewed[0].errors.clone().unwrap_or_default();
        assert_eq!(
            errors.get("symbol").map(Vec::as_slice),
            Some([crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT.to_string()].as_slice())
        );

        // A row that names the property by ID alone links it at import.
        let imported = service
            .import_activities(vec![alternative_import_row(Some("barn"), "")])
            .await;
        match imported {
            Ok(result) => assert_eq!(result.summary.imported, 0),
            Err(error) => assert!(
                error
                    .to_string()
                    .contains(crate::assets::ALTERNATIVE_ASSET_NOT_IN_ACCOUNT),
                "{error}"
            ),
        }
        assert!(activity_repository.get_activities().unwrap().is_empty());
    }

    #[tokio::test]
    async fn broker_sync_keeps_alternative_asset_rows_as_unlinked_drafts() {
        let (service, asset_service, _, quote_service) = alternative_assets_service();
        // An older property an activity created with a listing.
        let mut shed = create_test_asset_with_instrument(
            "shed",
            "SHED",
            None,
            Some(InstrumentType::Equity),
            "USD",
        );
        shed.kind = AssetKind::Property;
        shed.instrument_key = Some("EQUITY:SHED".to_string());
        asset_service.add_asset(shed);
        let synced = |asset: AssetResolutionInput| NewActivity {
            source_system: Some("SNAPTRADE".to_string()),
            ..transfer_in(asset)
        };

        let result = service
            .prepare_activities_for_sync(
                vec![
                    synced(manual_asset("COTTAGE", "PROPERTY")),
                    synced(AssetResolutionInput {
                        id: Some("barn".to_string()),
                        ..Default::default()
                    }),
                    synced(AssetResolutionInput {
                        symbol: Some("SHED".to_string()),
                        instrument_type: Some("EQUITY".to_string()),
                        quote_ccy: Some("USD".to_string()),
                        ..Default::default()
                    }),
                ],
                &create_test_account("acc-1", "USD"),
            )
            .await
            .expect("sync preparation runs");

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.prepared.len(), 3);
        for prepared in &result.prepared {
            assert_eq!(prepared.resolved_asset_id, None);
            assert_eq!(prepared.activity.status, Some(ActivityStatus::Draft));
            assert_eq!(prepared.activity.needs_review, Some(true));
        }
        assert!(
            asset_service
                .get_assets()
                .unwrap()
                .iter()
                .all(|asset| asset.display_code.as_deref() != Some("COTTAGE")),
            "no property created"
        );
        assert!(quote_service.updated_quotes().is_empty(), "nothing priced");
    }

    // ── The source's statement text (activities.description) ──────────────

    fn statement_row(
        line: i32,
        description: Option<&str>,
        comment: Option<&str>,
    ) -> ActivityImport {
        ActivityImport {
            payee: None,
            description: description.map(str::to_string),
            id: None,
            date: "2024-03-02".to_string(),
            symbol: String::new(),
            activity_type: "WITHDRAWAL".to_string(),
            quantity: None,
            unit_price: None,
            currency: "GBP".to_string(),
            fee: None,
            tax: None,
            amount: Some(dec!(12.40)),
            comment: comment.map(str::to_string),
            account_id: Some("acc-1".to_string()),
            account_name: None,
            symbol_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            provider_id: None,
            provider_symbol: None,
            errors: None,
            warnings: None,
            duplicate_of_id: None,
            duplicate_of_line_number: None,
            is_draft: false,
            is_valid: true,
            line_number: Some(line),
            fx_rate: None,
            subtype: None,
            asset_id: None,
            isin: None,
            force_import: false,
            is_external: Some(true),
            source_group_id: None,
            charges: None,
            source_record_id: None,
            metadata: None,
        }
    }

    fn statement_service() -> (ActivityService, Arc<MockActivityRepository>) {
        let account_service = Arc::new(MockAccountService::new());
        account_service.add_account(create_test_account("acc-1", "GBP"));
        let activity_repository = Arc::new(MockActivityRepository::new());
        let service = ActivityService::new(
            activity_repository.clone(),
            account_service,
            Arc::new(MockAssetService::new()),
            Arc::new(MockFxService::new()),
            Arc::new(MockQuoteService),
        );
        (service, activity_repository)
    }

    fn stored_rows(repository: &MockActivityRepository) -> Vec<Activity> {
        repository.activities.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn a_description_only_import_stores_the_text_as_the_description() {
        let (service, repository) = statement_service();

        let result = service
            .import_activities(vec![statement_row(1, Some("CARD TESCO STORES 3021"), None)])
            .await
            .expect("import");

        assert_eq!(result.summary.imported, 1);
        let stored = stored_rows(&repository);
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0].description.as_deref(),
            Some("CARD TESCO STORES 3021")
        );
        assert_eq!(
            stored[0].notes, None,
            "the description is not copied into notes"
        );
        assert_eq!(stored[0].source_system.as_deref(), Some("CSV"));
    }

    #[tokio::test]
    async fn a_notes_column_fills_notes_apart_from_the_description() {
        let (service, repository) = statement_service();

        service
            .import_activities(vec![statement_row(
                1,
                Some("CARD TESCO STORES 3021"),
                Some("Weekly shop"),
            )])
            .await
            .expect("import");

        let stored = stored_rows(&repository);
        assert_eq!(
            stored[0].description.as_deref(),
            Some("CARD TESCO STORES 3021")
        );
        assert_eq!(stored[0].notes.as_deref(), Some("Weekly shop"));
    }

    #[tokio::test]
    async fn a_blank_description_is_stored_as_none() {
        let (service, repository) = statement_service();

        service
            .import_activities(vec![statement_row(1, Some("   "), Some("Weekly shop"))])
            .await
            .expect("import");

        assert_eq!(stored_rows(&repository)[0].description, None);
    }

    /// Before the description had its own field, CSV imports sent the
    /// statement text as the comment and hashed it into the key. The same
    /// text sent as the description must hash to the same key, so a statement
    /// imported before the change is a duplicate when imported again.
    #[tokio::test]
    async fn reimporting_a_statement_imported_before_the_change_finds_duplicates() {
        let (service, repository) = statement_service();
        // The import as it ran before: the statement text arrived as the comment.
        service
            .import_activities(vec![
                statement_row(1, None, Some("CARD TESCO STORES 3021")),
                statement_row(2, None, Some("DD  BRITISH   GAS")),
            ])
            .await
            .expect("first import");
        let before = stored_rows(&repository);
        assert_eq!(before.len(), 2);
        assert!(before.iter().all(|row| row.description.is_none()));

        // The same file now maps that column to the description.
        let rows = vec![
            statement_row(1, Some("CARD TESCO STORES 3021"), None),
            // Whitespace is normalized before hashing, as before.
            statement_row(2, Some("DD BRITISH GAS"), None),
        ];
        let checked = service
            .check_activities_import(rows.clone())
            .await
            .expect("check");
        for row in &checked {
            assert!(
                row.duplicate_of_id.is_some(),
                "line {:?} should be a duplicate",
                row.line_number
            );
        }
        let result = service
            .import_activities(rows)
            .await
            .expect("second import");
        assert_eq!(result.summary.imported, 0);
        assert_eq!(stored_rows(&repository).len(), 2, "nothing imported twice");

        // After the migration copies the notes into the description, the
        // stored row's own key is unchanged.
        for mut row in before {
            let key = row.idempotency_key.clone();
            row.description = row.notes.clone();
            assert_eq!(
                Some(crate::activities::compute_activity_idempotency_key(
                    &row, None
                )),
                key
            );
        }
    }

    #[tokio::test]
    async fn a_description_row_keeps_its_key_when_the_note_differs() {
        let (service, repository) = statement_service();
        service
            .import_activities(vec![statement_row(1, Some("CARD TESCO STORES 3021"), None)])
            .await
            .expect("first import");
        let mut stored = stored_rows(&repository).remove(0);
        let key = stored.idempotency_key.clone();
        stored.notes = Some("Weekly shop".to_string());

        assert_eq!(
            Some(crate::activities::compute_activity_idempotency_key(
                &stored, None
            )),
            key
        );
    }

    fn description_edit(stored: &Activity, description: &str) -> ActivityUpdate {
        serde_json::from_value(serde_json::json!({
            "id": stored.id,
            "accountId": stored.account_id,
            "activityType": stored.activity_type,
            "activityDate": stored.activity_date.to_rfc3339(),
            "currency": stored.currency,
            "notes": stored.notes,
            "description": description,
        }))
        .expect("update")
    }

    /// The user's description wins over the bank file's: importing the file
    /// again finds the row by its stored key, adds nothing and keeps the edit.
    #[tokio::test]
    async fn reimporting_a_bank_file_after_a_description_edit_changes_nothing() {
        for edited in ["Tesco", ""] {
            let (service, repository) = statement_service();
            let rows = vec![statement_row(1, Some("CARD TESCO STORES 3021"), None)];
            service
                .import_activities(rows.clone())
                .await
                .expect("first import");
            let before = stored_rows(&repository).remove(0);
            service
                .update_activity(description_edit(&before, edited))
                .await
                .expect("edit description");

            reimport_finds_no_new_rows(&service, rows).await;
            let stored = stored_rows(&repository);
            assert_eq!(stored.len(), 1);
            assert_eq!(stored[0].description.as_deref().unwrap_or_default(), edited);
            assert_eq!(stored[0].idempotency_key, before.idempotency_key);
        }
    }

    /// Omitting the description keeps it; null and blank clear it. A null is
    /// never produced by serializing an update that leaves it out.
    #[test]
    fn a_description_patch_tells_omitted_from_cleared() {
        let parse = |patch: serde_json::Value| {
            let mut update = serde_json::json!({
                "id": "a", "accountId": "acc-1", "activityType": "DEPOSIT",
                "activityDate": "2024-03-02", "currency": "GBP",
            });
            for (key, value) in patch.as_object().unwrap() {
                update[key] = value.clone();
            }
            serde_json::from_value::<ActivityUpdate>(update).expect("update")
        };
        let omitted = parse(serde_json::json!({}));
        assert_eq!(omitted.description, None);
        assert!(serde_json::to_value(&omitted)
            .unwrap()
            .get("description")
            .is_none());
        for cleared in [serde_json::json!(null), serde_json::json!("")] {
            let update = parse(serde_json::json!({ "description": cleared }));
            assert_eq!(update.description.as_deref(), Some(""));
        }
    }

    /// A linked transfer's legs may each hold their own bank's text: a new
    /// pair starts with the form's on both, and an edit reaches one leg only.
    #[tokio::test]
    async fn a_description_edit_of_one_transfer_leg_leaves_the_other() {
        let (service, repository) = statement_service();
        let mut request: InternalTransferPairRequest = serde_json::from_value(serde_json::json!({
            "fromAccountId": "acc-1", "toAccountId": "acc-1",
            "activityDate": "2026-06-03T20:20:00Z",
            "sourceAmount": "100", "destinationAmount": "120",
            "sourceCurrency": "GBP", "destinationCurrency": "EUR",
            "description": "Exchange",
        }))
        .expect("request");
        let pair = service
            .save_internal_transfer_pair(request.clone())
            .await
            .expect("create pair");
        let texts = || {
            [&pair.transfer_out.id, &pair.transfer_in.id].map(|id| {
                stored_rows(&repository)
                    .into_iter()
                    .find(|row| &row.id == id)
                    .expect("leg")
                    .description
                    .unwrap_or_default()
            })
        };
        assert_eq!(texts(), ["Exchange", "Exchange"]);

        request.transfer_out_id = Some(pair.transfer_out.id.clone());
        request.transfer_in_id = Some(pair.transfer_in.id.clone());
        request.edited_activity_id = Some(pair.transfer_in.id.clone());
        request.description = Some("FX IN".to_string());
        service
            .save_internal_transfer_pair(request)
            .await
            .expect("edit pair");
        assert_eq!(texts(), ["Exchange", "FX IN"]);

        service
            .update_activity(description_edit(&pair.transfer_out, "FX OUT"))
            .await
            .expect("edit one leg");
        assert_eq!(texts(), ["FX OUT", "FX IN"]);
    }

    /// A payee name too long to store is an error on its row in the check, and
    /// an import that still sends the row stores nothing. The limit counts
    /// characters, not bytes, without the spaces around the name.
    #[tokio::test]
    async fn an_import_rejects_a_payee_name_that_is_too_long() {
        let (service, repository, _) = qa_import_service("USD", Vec::new());
        let row = |payee: String| ActivityImport {
            payee: Some(payee),
            amount: Some(dec!(12.40)),
            ..qa_import_row("qa-acc", "WITHDRAWAL", "USD")
        };
        let rows = || {
            vec![
                row(format!("  {}  ", "é".repeat(MAX_PAYEE_NAME_CHARS))),
                row("é".repeat(MAX_PAYEE_NAME_CHARS + 1)),
            ]
        };
        let has_payee_error = |row: &ActivityImport| {
            row.errors
                .as_ref()
                .is_some_and(|errors| errors.contains_key("payee"))
        };

        let checked = service.check_activities_import(rows()).await.unwrap();
        assert!(checked[0].is_valid && !has_payee_error(&checked[0]));
        assert!(!checked[1].is_valid && has_payee_error(&checked[1]));

        let result = service.import_activities(rows()).await.unwrap();
        assert!(!result.summary.success);
        assert!(has_payee_error(&result.activities[1]));
        assert!(repository.get_activities().unwrap().is_empty());
    }

    // ── Imports keyed by their notes before descriptions existed ──────────

    /// Imports a file the way the app did before descriptions: the mapper
    /// sent the first text column it picked as the comment.
    async fn import_before_description(
        service: &ActivityService,
        repository: &MockActivityRepository,
        rows: Vec<ActivityImport>,
    ) {
        let result = service.import_activities(rows).await.expect("old import");
        assert!(result.summary.success);
        repository.apply_description_migration();
    }

    async fn reimport_finds_no_new_rows(service: &ActivityService, rows: Vec<ActivityImport>) {
        let checked = service
            .check_activities_import(rows.clone())
            .await
            .expect("check");
        for row in &checked {
            assert!(
                row.duplicate_of_id.is_some(),
                "line {:?} should match its earlier import",
                row.line_number
            );
        }
        let result = service.import_activities(rows).await.expect("re-import");
        assert_eq!(result.summary.imported, 0);
    }

    /// A file with its notes column before its description column: the old
    /// mapper picked the notes column and hashed it. Imported again now, the
    /// rows key on the description, and match through their notes.
    #[tokio::test]
    async fn a_notes_column_before_the_description_column_is_not_imported_twice() {
        let (service, repository) = statement_service();
        // Old mapping: Notes was the comment, Description was not mapped.
        import_before_description(
            &service,
            &repository,
            vec![
                statement_row(1, None, Some("Weekly shop")),
                statement_row(2, None, Some("Gas bill")),
            ],
        )
        .await;

        let mut gas = statement_row(2, Some("DD BRITISH GAS"), Some("Gas bill"));
        gas.amount = Some(dec!(12.40));
        reimport_finds_no_new_rows(
            &service,
            vec![
                statement_row(1, Some("CARD TESCO STORES 3021"), Some("Weekly shop")),
                gas,
            ],
        )
        .await;
        assert_eq!(stored_rows(&repository).len(), 2);
    }

    /// The same file is still found after the migration's copy of the note is
    /// edited or cleared: the stored key proves the imported text.
    #[tokio::test]
    async fn the_notes_hint_survives_a_description_edit() {
        for edited in [Some("Tesco"), None] {
            let (service, repository) = statement_service();
            import_before_description(
                &service,
                &repository,
                vec![statement_row(1, None, Some("Weekly shop"))],
            )
            .await;
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].description = edited.map(str::to_string);
                stored[0].notes = Some("Edited note".to_string());
            }

            reimport_finds_no_new_rows(
                &service,
                vec![statement_row(
                    1,
                    Some("CARD TESCO STORES 3021"),
                    Some("Weekly shop"),
                )],
            )
            .await;
            assert_eq!(stored_rows(&repository).len(), 1);
        }
    }

    /// A column named exactly "Comment" was reserved for the comment field
    /// whatever its place; now it is the notes and Description the text.
    #[tokio::test]
    async fn a_column_named_comment_is_not_imported_twice() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some("reimbursable"))],
        )
        .await;

        reimport_finds_no_new_rows(
            &service,
            vec![statement_row(
                1,
                Some("FPI ACME LTD SALARY"),
                Some("reimbursable"),
            )],
        )
        .await;
    }

    /// A file whose only text column is "comment", as the app's own older
    /// exports were: the text is now read as the note, and keeps its key.
    #[tokio::test]
    async fn a_file_with_only_a_comment_column_is_not_imported_twice() {
        let (service, repository) = statement_service();
        let rows = vec![statement_row(1, None, Some("CARD TESCO STORES 3021"))];
        import_before_description(&service, &repository, rows.clone()).await;

        reimport_finds_no_new_rows(&service, rows).await;
        assert_eq!(stored_rows(&repository).len(), 1);
    }

    /// One stored row absorbs one incoming row, the first in file order; a
    /// second row on the same day with the same amount and notes imports.
    #[tokio::test]
    async fn a_legacy_row_absorbs_only_the_first_matching_row() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some("Coffee"))],
        )
        .await;
        let stored_id = stored_rows(&repository)[0].id.clone();

        let rows = vec![
            statement_row(1, Some("CARD PRET 1001"), Some("Coffee")),
            statement_row(2, Some("CARD PRET 1002"), Some("Coffee")),
        ];
        let checked = service
            .check_activities_import(rows.clone())
            .await
            .expect("check");
        assert_eq!(
            checked[0].duplicate_of_id.as_deref(),
            Some(stored_id.as_str())
        );
        assert_eq!(checked[1].duplicate_of_id, None);
        assert_eq!(checked[1].duplicate_of_line_number, None);

        let result = service.import_activities(rows).await.expect("re-import");
        assert_eq!(result.summary.imported, 1);
        let stored = stored_rows(&repository);
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[1].description.as_deref(), Some("CARD PRET 1002"));
    }

    /// An exact match reserves its stored row before any hint is tried, even
    /// when the hinted row comes first in the file.
    #[tokio::test]
    async fn an_exact_match_reserves_its_row_before_a_hint() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some("Coffee"))],
        )
        .await;
        let stored_id = stored_rows(&repository)[0].id.clone();

        let rows = vec![
            // Would match through its notes.
            statement_row(1, Some("CARD PRET 1001"), Some("Coffee")),
            // Matches exactly: its description is the old key's text.
            statement_row(2, Some("Coffee"), None),
        ];
        let checked = service
            .check_activities_import(rows.clone())
            .await
            .expect("check");
        assert_eq!(checked[0].duplicate_of_id, None);
        assert_eq!(
            checked[1].duplicate_of_id.as_deref(),
            Some(stored_id.as_str())
        );
        let result = service.import_activities(rows).await.expect("re-import");
        assert_eq!(result.summary.imported, 1);
    }

    /// A row imported since descriptions exist is never matched through
    /// notes, even when another row's notes equal its description.
    #[tokio::test]
    async fn a_row_imported_after_the_change_is_never_treated_as_legacy() {
        let (service, repository) = statement_service();
        repository.apply_description_migration();
        service
            .import_activities(vec![statement_row(1, Some("Coffee"), None)])
            .await
            .expect("new import");

        let rows = vec![statement_row(1, Some("CARD PRET 1001"), Some("Coffee"))];
        let checked = service
            .check_activities_import(rows.clone())
            .await
            .expect("check");
        assert_eq!(checked[0].duplicate_of_id, None);
        let result = service
            .import_activities(rows)
            .await
            .expect("second import");
        assert_eq!(result.summary.imported, 1);
    }

    /// A manual activity with the same values and note is not an import, so
    /// it is never matched through notes.
    #[tokio::test]
    async fn a_manual_activity_is_never_treated_as_legacy() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some("Coffee"))],
        )
        .await;
        for row in repository.activities.lock().unwrap().iter_mut() {
            row.source_system = Some("MANUAL".to_string());
        }

        let rows = vec![statement_row(1, Some("CARD PRET 1001"), Some("Coffee"))];
        let checked = service.check_activities_import(rows).await.expect("check");
        assert_eq!(checked[0].duplicate_of_id, None);
    }

    /// The notes hint composes with the other variants: an old trade keyed
    /// with its note and without final cash is found, also by a row that
    /// now carries a source ID its earlier import did not have, and only
    /// while the stored row still holds the same values.
    #[tokio::test]
    async fn the_notes_hint_composes_with_final_cash_and_source_id_variants() {
        for (with_source_id, edited) in [(false, false), (true, false), (false, true)] {
            let (service, repository, mut import) = legacy_trade_import_fixture("BUY");
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].source_system = Some("CSV".to_string());
                stored[0].notes = Some("Old note".to_string());
                stored[0].amount = None;
                stored[0].idempotency_key = Some(
                    crate::activities::compute_activity_idempotency_key(&stored[0], None),
                );
                stored[0].amount = Some(dec!(105));
                if edited {
                    stored[0].unit_price = Some(dec!(16));
                }
            }
            repository.apply_description_migration();
            import.description = Some("BOUGHT 7 CUSTOM @ 15".to_string());
            import.comment = Some("Old note".to_string());
            if with_source_id {
                import.source_record_id = Some("statement-ref-1".to_string());
            }

            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            let expected = (!edited).then_some("legacy-trade");
            assert_eq!(
                checked[0].duplicate_of_id.as_deref(),
                expected,
                "source id {with_source_id}, edited {edited}"
            );
            let result = service.import_activities(vec![import]).await.unwrap();
            assert_eq!(result.summary.imported, u32::from(edited));
        }
    }

    /// A blank cell in a mapped notes column: the old import keyed the row
    /// with no text at all.
    #[tokio::test]
    async fn a_blank_note_before_the_description_is_not_imported_twice() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some(""))],
        )
        .await;

        reimport_finds_no_new_rows(
            &service,
            vec![statement_row(1, Some("CARD TESCO STORES 3021"), Some(""))],
        )
        .await;
    }

    /// A trade file without an amount column: the old key had no cash, while
    /// the stored trade holds the cash derived at import. It is found while
    /// the stored values are unchanged, and not once its price was edited.
    #[tokio::test]
    async fn the_notes_hint_finds_an_old_trade_imported_without_an_amount() {
        for edited in [false, true] {
            let (service, repository, mut import) = legacy_trade_import_fixture("BUY");
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].source_system = Some("CSV".to_string());
                stored[0].notes = Some("Old note".to_string());
                stored[0].amount = None;
                stored[0].idempotency_key = Some(
                    crate::activities::compute_activity_idempotency_key(&stored[0], None),
                );
                stored[0].amount = Some(dec!(105));
                if edited {
                    stored[0].unit_price = Some(dec!(16));
                }
            }
            repository.apply_description_migration();
            import.amount = None;
            import.description = Some("BOUGHT 7 CUSTOM @ 15".to_string());
            import.comment = Some("Old note".to_string());

            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            assert_eq!(
                checked[0].duplicate_of_id.as_deref(),
                (!edited).then_some("legacy-trade"),
                "edited {edited}"
            );
            let result = service.import_activities(vec![import]).await.unwrap();
            assert_eq!(
                result.summary.imported,
                u32::from(edited),
                "edited {edited}"
            );
        }
    }

    /// Wealthfolio's export carries the description and the current note in
    /// their own columns. After the user edits the note, importing the export
    /// again finds every row and changes no text. An edited description has
    /// no such guarantee: the export then carries text the stored key does
    /// not hash, so its row may import again, as with edited notes before.
    #[tokio::test]
    async fn reimporting_an_export_after_a_note_edit_adds_no_duplicate() {
        let (service, repository) = statement_service();
        service
            .import_activities(vec![statement_row(1, Some("CARD TESCO STORES 3021"), None)])
            .await
            .expect("first import");
        repository.activities.lock().unwrap()[0].notes = Some("Weekly shop".to_string());

        // The export's description and comment columns, mapped back.
        reimport_finds_no_new_rows(
            &service,
            vec![statement_row(
                1,
                Some("CARD TESCO STORES 3021"),
                Some("Weekly shop"),
            )],
        )
        .await;
        let stored = stored_rows(&repository);
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0].description.as_deref(),
            Some("CARD TESCO STORES 3021")
        );
        assert_eq!(stored[0].notes.as_deref(), Some("Weekly shop"));
    }

    /// A file with Description before Notes: the old mapper hashed the
    /// description column, blank on this row, while the row now keys on its
    /// note. It matches through a key with no text.
    #[tokio::test]
    async fn a_blank_description_before_a_note_is_not_imported_twice() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some(""))],
        )
        .await;

        reimport_finds_no_new_rows(
            &service,
            vec![statement_row(1, Some(""), Some("Weekly shop"))],
        )
        .await;
        let stored = stored_rows(&repository);
        assert_eq!(stored.len(), 1);
    }

    /// An old trade keyed by its symbol, before its asset existed: the hint
    /// finds it under the symbol key when the row resolves to the asset the
    /// stored trade holds, and not when the stored trade holds another.
    #[tokio::test]
    async fn the_notes_hint_finds_a_symbol_keyed_trade_of_the_same_asset_only() {
        for stored_asset in ["asset-custom", "asset-other"] {
            let (service, repository, mut import) = legacy_trade_import_fixture("BUY");
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].source_system = Some("CSV".to_string());
                stored[0].notes = Some("Old note".to_string());
                stored[0].asset_id = Some(stored_asset.to_string());
                stored[0].idempotency_key = Some(crate::activities::compute_idempotency_key(
                    "acc-1",
                    &crate::activities::idempotency_activity_type("BUY", None, None),
                    &stored[0].activity_date,
                    Some("CUSTOM"),
                    Some(dec!(7)),
                    Some(dec!(15)),
                    Some(dec!(105)),
                    None,
                    "EUR",
                    None,
                    Some("Old note"),
                ));
            }
            repository.apply_description_migration();
            import.description = Some("BOUGHT 7 CUSTOM @ 15".to_string());
            import.comment = Some("Old note".to_string());

            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            let same_asset = stored_asset == "asset-custom";
            assert_eq!(
                checked[0].duplicate_of_id.as_deref(),
                same_asset.then_some("legacy-trade"),
                "stored asset {stored_asset}"
            );
            let result = service.import_activities(vec![import]).await.unwrap();
            assert_eq!(result.summary.imported, u32::from(!same_asset));
        }
    }

    // ── The source's payee name in duplicate keys ─────────────────────────

    fn payee_row(
        line: i32,
        payee: Option<&str>,
        description: Option<&str>,
        comment: Option<&str>,
    ) -> ActivityImport {
        ActivityImport {
            payee: payee.map(str::to_string),
            ..statement_row(line, description, comment)
        }
    }

    /// Two rows of one day, amount and description with different payees are
    /// two transactions, in the check as in the import, and a later import
    /// finds both, also after the user edits a note or a description.
    #[tokio::test]
    async fn rows_that_differ_only_by_payee_import_once_each() {
        let (service, repository) = statement_service();
        let rows = || {
            vec![
                payee_row(1, Some("Cafe Nero"), Some("CARD PAYMENT"), None),
                payee_row(2, Some("Tesco"), Some("CARD PAYMENT"), None),
                payee_row(3, None, Some("CARD PAYMENT"), None),
                payee_row(4, Some("Tesco"), None, None),
            ]
        };
        let checked = service.check_activities_import(rows()).await.unwrap();
        assert!(checked
            .iter()
            .all(|row| row.duplicate_of_id.is_none() && row.duplicate_of_line_number.is_none()));
        let result = service.import_activities(rows()).await.unwrap();
        assert_eq!(result.summary.imported, 4);

        for row in repository.activities.lock().unwrap().iter_mut() {
            row.notes = Some("A note".to_string());
            row.description = Some("Edited".to_string());
        }
        reimport_finds_no_new_rows(&service, rows()).await;
        assert_eq!(stored_rows(&repository).len(), 4);
    }

    /// Importing Wealthfolio's own export after a note edit finds the row:
    /// with a payee name, the note is not part of the key. After a description
    /// edit the export carries text the stored key does not hash, so the row
    /// imports again.
    #[tokio::test]
    async fn an_export_of_a_payee_row_is_found_after_a_note_edit_only() {
        for (payee, description) in [
            (Some("Cafe Nero"), None),
            (Some("Cafe Nero"), Some("CARD 3021")),
        ] {
            let (service, _repository) = statement_service();
            let import = |description, comment| vec![payee_row(1, payee, description, comment)];
            service
                .import_activities(import(description, None))
                .await
                .unwrap();
            reimport_finds_no_new_rows(&service, import(description, Some("Lunch"))).await;

            let edited = import(Some("My own text"), Some("Lunch"));
            let checked = service
                .check_activities_import(edited.clone())
                .await
                .unwrap();
            assert_eq!(checked[0].duplicate_of_id, None);
            let result = service.import_activities(edited).await.unwrap();
            assert_eq!(result.summary.imported, 1);
        }
    }

    /// An import before descriptions hashed one column of the file: its payee
    /// column, its description column, its notes column, or a blank cell of
    /// one of them. The same file with all its columns finds each of them.
    #[tokio::test]
    async fn a_file_with_a_payee_column_is_not_imported_twice() {
        let (payee, description, note) = ("Cafe Nero", "CARD 3021", "Lunch");
        for (hashed, row) in [
            (payee, (Some(payee), Some(description), Some(note))),
            (payee, (Some(payee), None, None)),
            (description, (Some(payee), Some(description), Some(note))),
            (note, (Some(payee), Some(description), Some(note))),
            // A blank cell of the column it hashed.
            ("", (Some(""), Some(description), None)),
            ("", (Some(payee), Some(""), None)),
            ("", (Some(payee), Some(description), Some(""))),
            ("", (Some(""), Some(""), Some(note))),
        ] {
            let (service, repository) = statement_service();
            import_before_description(
                &service,
                &repository,
                vec![statement_row(1, None, Some(hashed))],
            )
            .await;
            // Edits since do not hide it.
            repository.activities.lock().unwrap()[0].description = Some("Edited".to_string());
            let (payee, description, comment) = row;
            reimport_finds_no_new_rows(&service, vec![payee_row(1, payee, description, comment)])
                .await;
            assert_eq!(stored_rows(&repository).len(), 1, "{hashed:?} {row:?}");
        }
    }

    /// An old import kept one of two rows that shared a day, an amount and a
    /// description. The first takes it; the one with the other payee imports.
    #[tokio::test]
    async fn a_legacy_row_absorbs_one_of_two_rows_that_differ_by_payee() {
        let (service, repository) = statement_service();
        import_before_description(
            &service,
            &repository,
            vec![statement_row(1, None, Some("CARD PAYMENT"))],
        )
        .await;
        let stored_id = stored_rows(&repository)[0].id.clone();
        let rows = vec![
            payee_row(1, Some("Cafe Nero"), Some("CARD PAYMENT"), None),
            payee_row(2, Some("Tesco"), Some("CARD PAYMENT"), None),
        ];
        let checked = service.check_activities_import(rows.clone()).await.unwrap();
        assert_eq!(checked[0].duplicate_of_id, Some(stored_id));
        assert_eq!(checked[1].duplicate_of_id, None);
        let result = service.import_activities(rows).await.unwrap();
        assert_eq!(result.summary.imported, 1);
    }

    /// A row imported since descriptions exist, without a payee name, is not
    /// taken for the old import of a row that has one.
    #[tokio::test]
    async fn a_payee_row_does_not_match_a_row_imported_after_the_change() {
        let (service, repository) = statement_service();
        repository.apply_description_migration();
        service
            .import_activities(vec![statement_row(1, Some("CARD PAYMENT"), None)])
            .await
            .unwrap();
        let result = service
            .import_activities(vec![payee_row(
                1,
                Some("Tesco"),
                Some("CARD PAYMENT"),
                None,
            )])
            .await
            .unwrap();
        assert_eq!(result.summary.imported, 1);
    }

    /// The payee hint composes with the symbol key, missing final cash and
    /// source ID variants, and still requires the stored values.
    #[tokio::test]
    async fn the_payee_hint_composes_with_the_other_variants() {
        for (by_symbol, with_source_id, edited) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (false, false, true),
        ] {
            let (service, repository, mut import) = legacy_trade_import_fixture("BUY");
            {
                let mut stored = repository.activities.lock().unwrap();
                let row = &mut stored[0];
                row.source_system = Some("CSV".to_string());
                row.notes = Some("Broker Ltd".to_string());
                row.idempotency_key = Some(crate::activities::compute_idempotency_key(
                    "acc-1",
                    "BUY",
                    &row.activity_date,
                    Some(if by_symbol { "CUSTOM" } else { "asset-custom" }),
                    Some(dec!(7)),
                    Some(dec!(15)),
                    None,
                    None,
                    "EUR",
                    None,
                    Some("Broker Ltd"),
                ));
                if edited {
                    row.amount = Some(dec!(106));
                }
            }
            repository.apply_description_migration();
            import.payee = Some("Broker Ltd".to_string());
            import.description = Some("BOUGHT 7 CUSTOM @ 15".to_string());
            if with_source_id {
                import.source_record_id = Some("statement-ref-1".to_string());
            }

            let case = format!("symbol {by_symbol}, source id {with_source_id}, edited {edited}");
            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            assert_eq!(
                checked[0].duplicate_of_id.as_deref(),
                (!edited).then_some("legacy-trade"),
                "{case}"
            );
            let result = service.import_activities(vec![import]).await.unwrap();
            assert_eq!(result.summary.imported, u32::from(edited), "{case}");
        }
    }

    /// A trade keyed with a payee name before its cash was derived is compared
    /// with the name its source gave, which the activity does not hold.
    #[tokio::test]
    async fn a_trade_keyed_without_cash_matches_on_its_stored_payee_name() {
        for (payee, duplicate) in [("Broker Ltd", true), ("Another Ltd", false)] {
            let (service, repository, mut import) = legacy_trade_import_fixture("BUY");
            {
                let mut stored = repository.activities.lock().unwrap();
                stored[0].amount = None;
                stored[0].idempotency_key = Some(
                    crate::activities::compute_activity_idempotency_key(&stored[0], Some(payee)),
                );
                stored[0].amount = Some(dec!(105));
            }
            repository
                .imported_payees
                .lock()
                .unwrap()
                .insert("legacy-trade".to_string(), payee.to_string());
            import.payee = Some("Broker Ltd".to_string());
            let checked = service
                .check_activities_import(vec![import.clone()])
                .await
                .unwrap();
            assert_eq!(checked[0].duplicate_of_id.is_some(), duplicate, "{payee}");
            let result = service.import_activities(vec![import]).await.unwrap();
            assert_eq!(result.summary.imported, u32::from(!duplicate), "{payee}");
        }
    }

    /// A conversion whose label is in the payee column, which used to be the
    /// comment, still links its two rows.
    #[tokio::test]
    async fn an_fx_label_in_the_payee_column_links_the_two_rows() {
        let (service, repository) = statement_service();
        let leg = |line, activity_type: &str, currency: &str, amount| ActivityImport {
            activity_type: activity_type.to_string(),
            currency: currency.to_string(),
            amount: Some(amount),
            is_external: Some(false),
            ..payee_row(line, Some("Currency Exchange"), None, None)
        };
        let result = service
            .import_activities(vec![
                leg(1, "TRANSFER_IN", "EUR", dec!(11.60)),
                leg(2, "TRANSFER_OUT", "GBP", dec!(10)),
            ])
            .await
            .unwrap();
        assert_eq!(result.summary.imported, 2);
        let stored = stored_rows(&repository);
        assert!(stored[0].source_group_id.is_some());
        assert_eq!(stored[0].source_group_id, stored[1].source_group_id);
    }
}
