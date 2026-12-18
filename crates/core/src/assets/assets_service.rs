use log::{debug, error, info, warn};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::events::{DomainEvent, DomainEventSink, NoOpDomainEventSink};
use crate::fx::{get_normalization_rule, normalize_amount, normalize_currency_code};
use crate::quotes::{
    search_result_matches_query, QuoteServiceTrait, SymbolSearchResult, DATA_SOURCE_YAHOO,
};
use crate::taxonomies::TaxonomyServiceTrait;
use crate::utils::isin::looks_like_isin;
use futures::stream::{self, StreamExt};

use super::assets_model::{
    canonicalize_market_identity, normalize_quote_ccy_code, resolve_import_quote_ccy_precedence,
    resolve_quote_ccy_precedence, Asset, AssetKind, AssetProfile, AssetProfileUpdatePreview,
    AssetSpec, EnsureAssetsResult, InstrumentType, NewAsset, QuoteCcyResolutionSource, QuoteMode,
    UpdateAssetProfile,
};
use super::assets_traits::{AssetRepositoryTrait, AssetServiceTrait};
use super::auto_classification::{
    AutoClassificationService, ClassificationInput, ProviderProfileClassification,
};
use super::bond_identity::{resolve_bond_aliases, BondAliasResolution, BondIdentityClaims};
use super::{
    asset_provider_alias_symbols, parse_crypto_pair_symbol, parse_symbol_with_known_exchange,
    AssetMergePreview, AssetMergeReport, AssetResolutionInput, AssetResolutionOutput,
};
use crate::errors::{
    DatabaseError, Error, Result, ValidationError, ASSET_IDENTITY_CONFLICT_PREFIX,
};

// Import mic_to_currency for resolving exchange trading currencies
use wealthfolio_market_data::{
    canonicalize_exchange_mic, exchanges_for_currency, has_unrecognized_dotted_suffix,
    mic_to_currency, yahoo_equity_base_to_provider, yahoo_equity_provider_symbol_to_canonical,
    ExchangeMap, InstrumentId as MarketInstrumentId, ProviderId, ProviderInstrument, QuoteContext,
    ResolutionSource, ResolvedInstrument, ResolverChain, SymbolResolver,
};

/// Converts a provider's asset_type string to our InstrumentType enum.
/// Provider data uses various naming conventions (e.g., "CRYPTOCURRENCY", "ETF", "Equity").
/// Returns None if the string doesn't map to a known type (caller decides fallback).
fn parse_instrument_type_from_provider(asset_type: &str) -> Option<InstrumentType> {
    match asset_type.to_uppercase().as_str() {
        "CRYPTOCURRENCY" | "CRYPTO" => Some(InstrumentType::Crypto),
        "EQUITY" | "STOCK" | "ETF" | "MUTUALFUND" | "MUTUAL FUND" | "INDEX" => {
            Some(InstrumentType::Equity)
        }
        "CURRENCY" | "FOREX" | "FX" => Some(InstrumentType::Fx),
        "OPTION" => Some(InstrumentType::Option),
        "COMMODITY" => Some(InstrumentType::Metal),
        _ => None,
    }
}

fn normalized_lookup_key(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_uppercase())
}

fn instrument_key_for_identity(
    symbol: &str,
    exchange_mic: Option<&str>,
    instrument_type: Option<&InstrumentType>,
    quote_ccy: Option<&str>,
) -> Option<String> {
    let upper_symbol = normalized_lookup_key(symbol)?;
    let instrument_type = instrument_type?;
    match instrument_type {
        InstrumentType::Crypto | InstrumentType::Fx => quote_ccy.and_then(|ccy| {
            normalized_lookup_key(ccy)
                .map(|ccy| format!("{}:{}/{}", instrument_type.as_db_str(), upper_symbol, ccy))
        }),
        _ => exchange_mic.and_then(normalized_lookup_key).map(|mic| {
            format!(
                "{}:{}@{}",
                instrument_type.as_db_str(),
                upper_symbol,
                canonicalize_exchange_mic(&mic)
            )
        }),
    }
}

fn asset_metadata_isin(asset: &Asset) -> Option<String> {
    asset
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("identifiers"))
        .and_then(|identifiers| identifiers.get("isin"))
        .and_then(|value| value.as_str())
        .and_then(normalized_lookup_key)
}

/// Fill missing bond fields without overwriting saved terms. A conflicting set
/// must not acquire a Treasury type that would certify it for calculated pricing.
fn merge_bond_profile(
    symbol: Option<&str>,
    metadata: &mut Option<serde_json::Value>,
    profile: &super::assets_model::BondSpec,
) -> Result<()> {
    let saved_claims = BondIdentityClaims::new(symbol, metadata.as_ref());
    let profile_claims = BondIdentityClaims::new(profile.isin.as_deref(), None);
    if profile_claims.isins.is_empty()
        || saved_claims.unique_group().is_none()
        || saved_claims.unique_group() != profile_claims.unique_group()
        || (!saved_claims.isins.is_empty() && saved_claims.isins != profile_claims.isins)
    {
        return Err(Error::Asset(
            "Bond profile identity does not match the asset".into(),
        ));
    }
    let root = metadata.get_or_insert_with(|| serde_json::json!({}));
    if root.is_null() {
        *root = serde_json::json!({});
    }
    let root = root
        .as_object_mut()
        .ok_or_else(|| Error::Asset("Invalid asset metadata object".into()))?;
    let bond = root.entry("bond").or_insert_with(|| serde_json::json!({}));
    if bond.is_null() {
        *bond = serde_json::json!({});
    }
    let saved: super::assets_model::BondSpec = serde_json::from_value(bond.clone())
        .map_err(|_| Error::Asset("Invalid bond metadata object".into()))?;
    let compatible = saved
        .coupon_rate
        .is_none_or(|v| Some(v) == profile.coupon_rate)
        && saved
            .maturity_date
            .is_none_or(|v| Some(v) == profile.maturity_date)
        && saved
            .face_value
            .is_none_or(|v| Some(v) == profile.face_value)
        && saved
            .coupon_frequency
            .as_ref()
            .is_none_or(|v| Some(v) == profile.coupon_frequency.as_ref());
    let values = serde_json::to_value(profile).map_err(|e| Error::Asset(e.to_string()))?;
    let bond = bond
        .as_object_mut()
        .ok_or_else(|| Error::Asset("Invalid bond metadata object".into()))?;
    let values = values
        .as_object()
        .ok_or_else(|| Error::Asset("Invalid bond profile object".into()))?;
    for (key, value) in values {
        if key == "treasuryType" && !compatible {
            continue;
        }
        if !value.is_null() && bond.get(key).is_none_or(|v| v.is_null()) {
            bond.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

struct AssetResolutionLocalIndex {
    assets: Vec<Asset>,
    by_id: HashMap<String, usize>,
    by_isin: HashMap<String, Vec<usize>>,
    by_instrument_key: HashMap<String, usize>,
    by_symbol: HashMap<String, Vec<usize>>,
    by_provider_alias: HashMap<String, Vec<usize>>,
}

impl AssetResolutionLocalIndex {
    fn new(assets: Vec<Asset>) -> Self {
        let mut by_id = HashMap::new();
        let mut by_isin: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_instrument_key = HashMap::new();
        let mut by_symbol: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_provider_alias: HashMap<String, Vec<usize>> = HashMap::new();

        for (idx, asset) in assets.iter().enumerate() {
            by_id.insert(asset.id.clone(), idx);
            if let Some(isin) = asset_metadata_isin(asset) {
                by_isin.entry(isin).or_default().push(idx);
            }
            if let Some(key) = asset.instrument_key.as_ref() {
                by_instrument_key.insert(key.clone(), idx);
            }
            if let Some(symbol) = asset
                .instrument_symbol
                .as_deref()
                .and_then(normalized_lookup_key)
            {
                by_symbol.entry(symbol).or_default().push(idx);
            }
            // FX pairs are app-managed rates, never what an import row holds;
            // a crypto pair's provider symbol (BTC-USD) is also the coin's.
            if asset.kind != AssetKind::Fx {
                for alias in asset_provider_alias_symbols(asset) {
                    if let Some(alias) = normalized_lookup_key(&alias) {
                        by_provider_alias.entry(alias).or_default().push(idx);
                    }
                }
            }
        }

        Self {
            assets,
            by_id,
            by_isin,
            by_instrument_key,
            by_symbol,
            by_provider_alias,
        }
    }

    fn asset(&self, idx: usize) -> Option<Asset> {
        self.assets.get(idx).cloned()
    }

    fn find_by_id(&self, asset_id: Option<&str>) -> Option<Asset> {
        let asset_id = asset_id?.trim();
        self.by_id.get(asset_id).and_then(|idx| self.asset(*idx))
    }

    fn asset_matches_identity(
        asset: &Asset,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
        expected_key: Option<&str>,
    ) -> bool {
        if let (Some(expected), Some(actual)) = (expected_key, asset.instrument_key.as_deref()) {
            if expected == actual {
                return true;
            }
        }

        let Some(upper_symbol) = normalized_lookup_key(symbol) else {
            return false;
        };
        let Some(asset_symbol) = asset
            .instrument_symbol
            .as_deref()
            .and_then(normalized_lookup_key)
        else {
            return false;
        };
        if asset_symbol != upper_symbol {
            return false;
        }
        if let Some(expected_type) = instrument_type {
            if asset.instrument_type.as_ref() != Some(expected_type) {
                return false;
            }
        }
        match instrument_type {
            Some(InstrumentType::Crypto | InstrumentType::Fx) => {
                quote_ccy.is_none_or(|quote| asset.quote_ccy.eq_ignore_ascii_case(quote.trim()))
            }
            Some(InstrumentType::Option) => true,
            _ => match (exchange_mic, asset.instrument_exchange_mic.as_deref()) {
                (Some(expected), Some(actual)) => actual.eq_ignore_ascii_case(expected),
                (Some(_), _) => false,
                _ => {
                    quote_ccy.is_none_or(|quote| asset.quote_ccy.eq_ignore_ascii_case(quote.trim()))
                }
            },
        }
    }

    fn select_identity_match(
        &self,
        matches: Vec<usize>,
        exchange_mic: Option<&str>,
        quote_ccy: Option<&str>,
        instrument_type: Option<&InstrumentType>,
    ) -> Option<Asset> {
        let disambiguated = exchange_mic.is_some()
            || matches!(
                (instrument_type, quote_ccy),
                (Some(InstrumentType::Crypto | InstrumentType::Fx), Some(_))
            );
        if disambiguated {
            return matches.into_iter().next().and_then(|idx| self.asset(idx));
        }
        (matches.len() == 1)
            .then(|| matches[0])
            .and_then(|idx| self.asset(idx))
    }

    fn find_by_identity(
        &self,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<Asset> {
        let expected_key =
            instrument_key_for_identity(symbol, exchange_mic, instrument_type, quote_ccy);
        if let Some(idx) = expected_key
            .as_deref()
            .and_then(|key| self.by_instrument_key.get(key))
        {
            return self.asset(*idx);
        }

        let symbol_key = normalized_lookup_key(symbol)?;
        let matches = self
            .by_symbol
            .get(&symbol_key)?
            .iter()
            .copied()
            .filter(|idx| {
                self.assets.get(*idx).is_some_and(|asset| {
                    Self::asset_matches_identity(
                        asset,
                        symbol,
                        exchange_mic,
                        instrument_type,
                        quote_ccy,
                        expected_key.as_deref(),
                    )
                })
            })
            .collect();

        self.select_identity_match(matches, exchange_mic, quote_ccy, instrument_type)
    }

    fn find_by_isin(
        &self,
        isin: Option<&str>,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<Asset> {
        let isin = isin.and_then(normalized_lookup_key)?;
        let candidates = self.by_isin.get(&isin)?;
        if candidates.len() == 1 {
            return self.asset(candidates[0]);
        }

        let expected_key =
            instrument_key_for_identity(symbol, exchange_mic, instrument_type, quote_ccy);
        let matches = candidates
            .iter()
            .copied()
            .filter(|idx| {
                self.assets.get(*idx).is_some_and(|asset| {
                    Self::asset_matches_identity(
                        asset,
                        symbol,
                        exchange_mic,
                        instrument_type,
                        quote_ccy,
                        expected_key.as_deref(),
                    )
                })
            })
            .collect();
        self.select_identity_match(matches, exchange_mic, quote_ccy, instrument_type)
    }

    fn find_by_provider_alias(
        &self,
        provider_symbol: &str,
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<Asset> {
        let alias = normalized_lookup_key(provider_symbol)?;
        let candidates = self.by_provider_alias.get(&alias)?;
        if candidates.len() == 1 {
            return self.asset(candidates[0]);
        }

        let expected_key =
            instrument_key_for_identity(symbol, exchange_mic, instrument_type, quote_ccy);
        let matches = candidates
            .iter()
            .copied()
            .filter(|idx| {
                self.assets.get(*idx).is_some_and(|asset| {
                    Self::asset_matches_identity(
                        asset,
                        symbol,
                        exchange_mic,
                        instrument_type,
                        quote_ccy,
                        expected_key.as_deref(),
                    )
                })
            })
            .collect();
        self.select_identity_match(matches, exchange_mic, quote_ccy, instrument_type)
    }

    #[allow(clippy::too_many_arguments)]
    fn find_for_import_input(
        &self,
        asset_id: Option<&str>,
        isin: Option<&str>,
        source_symbol: &str,
        canonical_symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        quote_ccy: Option<&str>,
    ) -> Option<Asset> {
        self.find_by_id(asset_id)
            .or_else(|| {
                self.find_by_isin(
                    isin,
                    canonical_symbol,
                    exchange_mic,
                    instrument_type,
                    quote_ccy,
                )
            })
            .or_else(|| {
                self.find_by_identity(canonical_symbol, exchange_mic, instrument_type, quote_ccy)
            })
            .or_else(|| {
                self.find_by_provider_alias(
                    source_symbol,
                    canonical_symbol,
                    exchange_mic,
                    instrument_type,
                    quote_ccy,
                )
            })
    }
}

struct ImportProviderSelectionConstraints<'a> {
    source_symbol: &'a str,
    canonical_symbol: &'a str,
    exchange_mic: Option<&'a str>,
    quote_ccy: Option<&'a str>,
    instrument_type: Option<&'a InstrumentType>,
    instrument_type_is_explicit: bool,
    require_exact_provider_symbol: bool,
}

/// Service for managing assets
pub struct AssetService {
    quote_service: Arc<dyn QuoteServiceTrait>,
    asset_repository: Arc<dyn AssetRepositoryTrait>,
    taxonomy_service: Option<Arc<dyn TaxonomyServiceTrait>>,
    event_sink: Arc<dyn DomainEventSink>,
}

struct AssetEnrichmentOutcome {
    asset: Asset,
    multiplier_changed: bool,
}

impl AssetService {
    fn normalize_exchange_mic(value: Option<&str>) -> Option<String> {
        value
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_uppercase())
    }

    fn default_quote_mode_for_kind(kind: &AssetKind) -> QuoteMode {
        match kind {
            AssetKind::Investment | AssetKind::Fx => QuoteMode::Market,
            _ => QuoteMode::Manual,
        }
    }

    fn inferred_provider_config(
        quote_mode: QuoteMode,
        instrument_type: Option<&InstrumentType>,
        instrument_symbol: Option<&str>,
        exchange_mic: Option<&str>,
    ) -> Option<serde_json::Value> {
        if quote_mode != QuoteMode::Market {
            return None;
        }

        if matches!(instrument_type, Some(InstrumentType::Equity))
            && exchange_mic
                .is_some_and(|mic| matches!(mic.trim().to_uppercase().as_str(), "XETR" | "XFRA"))
            && instrument_symbol
                .map(str::trim)
                .is_some_and(looks_like_isin)
        {
            return Some(serde_json::json!({ "preferred_provider": "BOERSE_FRANKFURT" }));
        }

        // Yahoo no longer serves MOEX listings, and a bare ticker there resolves
        // to whatever other venue shares it (AFLT -> an Amundi ETF on XPAR).
        if matches!(instrument_type, Some(InstrumentType::Equity))
            && exchange_mic.is_some_and(|mic| mic.trim().eq_ignore_ascii_case("MISX"))
        {
            return Some(serde_json::json!({ "preferred_provider": "MOEX" }));
        }

        None
    }

    fn parse_asset_kind_input(
        symbol: &str,
        exchange_mic: Option<&str>,
    ) -> (AssetKind, Option<InstrumentType>) {
        let upper_symbol = symbol.trim().to_uppercase();
        if let Some((_base, quote)) = upper_symbol.rsplit_once('-') {
            let quote = quote.trim();
            let crypto_quotes = [
                "USD", "CAD", "EUR", "GBP", "JPY", "CHF", "AUD", "NZD", "HKD", "SGD", "CNY", "SEK",
                "NOK", "DKK", "PLN", "CZK", "HUF", "TRY", "MXN", "BRL", "KRW", "INR", "ZAR", "BTC",
                "ETH", "USDT", "USDC", "DAI", "BUSD", "USDP", "TUSD", "FDUSD",
            ];
            if crypto_quotes.contains(&quote) {
                return (AssetKind::Investment, Some(InstrumentType::Crypto));
            }
        }

        if crate::utils::occ_symbol::looks_like_occ_symbol(&upper_symbol) {
            return (AssetKind::Investment, Some(InstrumentType::Option));
        }

        if exchange_mic.is_some() {
            return (AssetKind::Investment, Some(InstrumentType::Equity));
        }

        if crate::fx::is_crypto_currency(&upper_symbol) {
            return (AssetKind::Investment, Some(InstrumentType::Crypto));
        }

        (AssetKind::Investment, Some(InstrumentType::Equity))
    }

    fn import_provider_search_symbols(
        source_symbol: &str,
        canonical_symbol: &str,
        exchange_mic: Option<&str>,
        quote_ccy: Option<&str>,
        instrument_type: Option<&InstrumentType>,
    ) -> Vec<String> {
        let source_symbol = source_symbol.trim();
        if source_symbol.is_empty() {
            return Vec::new();
        }

        let mut candidates = Vec::new();
        let is_unsuffixed_equity = exchange_mic.is_none()
            && !source_symbol.contains('.')
            && instrument_type
                .map(|instrument_type| matches!(instrument_type, InstrumentType::Equity))
                .unwrap_or(true)
            && !looks_like_isin(source_symbol);

        if is_unsuffixed_equity {
            if let Some(quote_ccy) = normalize_quote_ccy_code(quote_ccy) {
                let exchange_map = ExchangeMap::new();
                let provider: ProviderId = Cow::Borrowed("YAHOO");
                let provider_base = yahoo_equity_base_to_provider(canonical_symbol);

                for mic in exchanges_for_currency(&quote_ccy) {
                    let mic: Cow<'static, str> = Cow::Borrowed(*mic);
                    let Some(suffix) = exchange_map
                        .get_suffix(&mic, &provider)
                        .filter(|suffix| !suffix.is_empty())
                    else {
                        continue;
                    };
                    let candidate = format!("{provider_base}{suffix}");
                    if !candidate.eq_ignore_ascii_case(source_symbol)
                        && !candidates
                            .iter()
                            .any(|existing: &String| existing.eq_ignore_ascii_case(&candidate))
                    {
                        candidates.push(candidate);
                        break;
                    }
                }
            }
        }

        if !candidates
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(source_symbol))
        {
            candidates.push(source_symbol.to_string());
        }

        candidates
    }

    fn kind_from_instrument_type(instrument_type: &InstrumentType) -> AssetKind {
        match instrument_type {
            InstrumentType::Fx => AssetKind::Fx,
            _ => AssetKind::Investment,
        }
    }

    fn import_asset_review_symbol(
        symbol: &str,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
    ) -> Option<String> {
        let symbol = symbol.trim();
        if symbol.is_empty() {
            return None;
        }
        let is_exchange_qualified = instrument_type
            .map(|value| matches!(value, InstrumentType::Equity))
            .unwrap_or(true);
        if !is_exchange_qualified || symbol.contains('=') || looks_like_isin(symbol) {
            return Some(symbol.to_string());
        }

        let suffix = exchange_mic.and_then(|mic| {
            wealthfolio_market_data::ExchangeMap::new()
                .get_suffix(&Cow::Owned(mic.to_string()), &Cow::Borrowed("YAHOO"))
                .filter(|suffix| !suffix.is_empty())
                .map(str::to_string)
        });

        Some(match suffix {
            Some(suffix) => format!("{symbol}{suffix}"),
            None => symbol.to_string(),
        })
    }

    fn import_canonical_symbol(
        base_symbol: &str,
        instrument_type: Option<&InstrumentType>,
        provider_canonical_symbol: Option<String>,
    ) -> String {
        if let Some(symbol) = provider_canonical_symbol {
            return symbol;
        }

        match instrument_type {
            Some(InstrumentType::Crypto) => parse_crypto_pair_symbol(base_symbol)
                .map(|(base, _)| base)
                .unwrap_or_else(|| base_symbol.to_string()),
            Some(InstrumentType::Option) => {
                crate::utils::occ_symbol::normalize_option_symbol(base_symbol)
                    .unwrap_or_else(|| base_symbol.to_string())
            }
            _ => yahoo_equity_provider_symbol_to_canonical(base_symbol),
        }
    }

    fn provider_result_mic(result: &SymbolSearchResult) -> Option<&str> {
        result
            .canonical_exchange_mic
            .as_deref()
            .or(result.exchange_mic.as_deref())
    }

    fn provider_result_provider_id(result: &SymbolSearchResult) -> Option<&str> {
        result
            .provider_id
            .as_deref()
            .or(result.data_source.as_deref())
    }

    fn provider_result_provider_symbol(result: &SymbolSearchResult) -> &str {
        result.provider_symbol.as_deref().unwrap_or(&result.symbol)
    }

    fn provider_result_provider_symbol_matches_source(
        result: &SymbolSearchResult,
        source_symbol: &str,
    ) -> bool {
        let source_symbol = source_symbol.trim();
        !source_symbol.is_empty()
            && Self::provider_result_provider_symbol(result)
                .trim()
                .eq_ignore_ascii_case(source_symbol)
    }

    fn provider_result_matches_deterministic_provider_symbol(
        result: &SymbolSearchResult,
        constraints: &ImportProviderSelectionConstraints<'_>,
    ) -> bool {
        let Some(provider) = Self::provider_result_provider_id(result) else {
            return false;
        };
        let Some(instrument_type) = constraints.instrument_type else {
            return false;
        };
        let Some(instrument) = Self::instrument_id_from_identity(
            instrument_type,
            constraints.canonical_symbol,
            constraints.exchange_mic,
            constraints.quote_ccy,
        ) else {
            return false;
        };

        let context = QuoteContext {
            instrument,
            identifiers: Default::default(),
            overrides: None,
            currency_hint: constraints.quote_ccy.map(|ccy| Cow::Owned(ccy.to_string())),
            preferred_provider: Some(Cow::Owned(provider.to_string())),
            bond_metadata: None,
            custom_provider_code: None,
        };
        let provider_id: ProviderId = Cow::Owned(provider.to_string());
        let Some(deterministic_symbol) = ResolverChain::new()
            .resolve(&provider_id, &context)
            .ok()
            .filter(|resolved| resolved.source != ResolutionSource::RulesFallback)
            .map(|resolved| resolved.instrument.to_symbol_string())
        else {
            return false;
        };

        Self::provider_result_provider_symbol(result)
            .trim()
            .eq_ignore_ascii_case(deterministic_symbol.trim())
    }

    fn provider_result_canonical_matches(
        result: &SymbolSearchResult,
        canonical_symbol: &str,
    ) -> bool {
        let canonical_symbol = canonical_symbol.trim();
        !canonical_symbol.is_empty()
            && result
                .canonical_symbol
                .as_deref()
                .unwrap_or(&result.symbol)
                .trim()
                .eq_ignore_ascii_case(canonical_symbol)
    }

    fn provider_result_quote_matches(result: &SymbolSearchResult, quote_ccy: Option<&str>) -> bool {
        let Some(quote_ccy) = quote_ccy.map(str::trim).filter(|quote| !quote.is_empty()) else {
            return false;
        };

        result
            .currency
            .as_deref()
            .is_some_and(|currency| currency.trim().eq_ignore_ascii_case(quote_ccy))
    }

    fn provider_result_matches_import_instrument_type(
        result: &SymbolSearchResult,
        expected: Option<&InstrumentType>,
        expected_is_explicit: bool,
        source_symbol: &str,
    ) -> bool {
        let actual = InstrumentType::from_external_str(&result.quote_type);
        match expected {
            Some(InstrumentType::Crypto) => {
                actual == Some(InstrumentType::Crypto)
                    || (!expected_is_explicit
                        && Self::provider_result_provider_symbol_matches_source(
                            result,
                            source_symbol,
                        ))
            }
            Some(InstrumentType::Fx) => {
                actual == Some(InstrumentType::Fx)
                    || (!expected_is_explicit
                        && Self::provider_result_provider_symbol_matches_source(
                            result,
                            source_symbol,
                        ))
            }
            Some(InstrumentType::Equity) if expected_is_explicit => {
                actual.is_none_or(|actual| actual == InstrumentType::Equity)
            }
            Some(InstrumentType::Equity) => !matches!(
                actual,
                Some(
                    InstrumentType::Crypto
                        | InstrumentType::Fx
                        | InstrumentType::Option
                        | InstrumentType::Bond
                )
            ),
            Some(InstrumentType::Metal) => matches!(actual, Some(InstrumentType::Metal) | None),
            Some(InstrumentType::Option) => actual == Some(InstrumentType::Option),
            Some(InstrumentType::Bond) => actual == Some(InstrumentType::Bond),
            _ => true,
        }
    }

    fn provider_result_matches_import_constraints(
        result: &SymbolSearchResult,
        constraints: &ImportProviderSelectionConstraints<'_>,
    ) -> bool {
        if constraints.require_exact_provider_symbol
            && !Self::provider_result_provider_symbol_matches_source(
                result,
                constraints.source_symbol,
            )
        {
            return false;
        }

        if let Some(expected_mic) = constraints.exchange_mic {
            if !Self::provider_result_mic(result)
                .is_some_and(|mic| mic.eq_ignore_ascii_case(expected_mic))
            {
                return false;
            }
        }

        Self::provider_result_matches_import_instrument_type(
            result,
            constraints.instrument_type,
            constraints.instrument_type_is_explicit,
            constraints.source_symbol,
        )
    }

    fn import_provider_instrument_type(
        provider_result: Option<&SymbolSearchResult>,
        exchange_mic: Option<&str>,
    ) -> Option<InstrumentType> {
        let instrument_type = provider_result
            .and_then(|result| InstrumentType::from_external_str(&result.quote_type))?;
        if instrument_type == InstrumentType::Metal && exchange_mic.is_some() {
            return Some(InstrumentType::Equity);
        }

        Some(instrument_type)
    }

    fn provider_result_import_rank(
        result: &SymbolSearchResult,
        constraints: &ImportProviderSelectionConstraints<'_>,
    ) -> (u8, u8, u8, u8, u8, u8, u8, u8) {
        let actual_type = InstrumentType::from_external_str(&result.quote_type);
        let type_exact = constraints
            .instrument_type
            .is_some_and(|expected| actual_type.as_ref() == Some(expected));
        let explicit_type_exact = constraints.instrument_type_is_explicit && type_exact;
        let deterministic_provider_symbol =
            Self::provider_result_matches_deterministic_provider_symbol(result, constraints);
        let source_provider_symbol =
            Self::provider_result_provider_symbol_matches_source(result, constraints.source_symbol);
        let canonical_match =
            Self::provider_result_canonical_matches(result, constraints.canonical_symbol);
        let mic_match = constraints.exchange_mic.is_some_and(|expected_mic| {
            Self::provider_result_mic(result)
                .is_some_and(|mic| mic.eq_ignore_ascii_case(expected_mic))
        });
        let canonical_and_mic =
            canonical_match && (constraints.exchange_mic.is_none() || mic_match);
        let quote_match = Self::provider_result_quote_matches(result, constraints.quote_ccy);
        let has_provider_mic = Self::provider_result_mic(result).is_some();

        (
            explicit_type_exact as u8,
            deterministic_provider_symbol as u8,
            source_provider_symbol as u8,
            type_exact as u8,
            canonical_and_mic as u8,
            canonical_match as u8,
            quote_match as u8,
            has_provider_mic as u8,
        )
    }

    /// A search result names the imported instrument only on an exact identity
    /// match; the search also returns substring hits on symbols and names.
    fn provider_result_is_exact_for_import(
        result: &SymbolSearchResult,
        search_symbol: &str,
        constraints: &ImportProviderSelectionConstraints<'_>,
    ) -> bool {
        search_result_matches_query(result, search_symbol)
            || Self::provider_result_canonical_matches(result, constraints.canonical_symbol)
            || Self::provider_result_provider_symbol_matches_source(
                result,
                constraints.source_symbol,
            )
            || Self::provider_result_matches_deterministic_provider_symbol(result, constraints)
    }

    fn select_provider_result_for_import(
        results: Vec<SymbolSearchResult>,
        search_symbol: &str,
        constraints: &ImportProviderSelectionConstraints<'_>,
    ) -> Option<SymbolSearchResult> {
        results
            .into_iter()
            .filter(|result| {
                Self::provider_result_matches_import_constraints(result, constraints)
                    && Self::provider_result_is_exact_for_import(result, search_symbol, constraints)
            })
            .max_by(|a, b| {
                Self::provider_result_import_rank(a, constraints)
                    .cmp(&Self::provider_result_import_rank(b, constraints))
                    .then_with(|| {
                        a.score
                            .partial_cmp(&b.score)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            })
    }

    fn provider_instrument_from_symbol(
        instrument_type: Option<&InstrumentType>,
        provider_symbol: &str,
        quote_ccy: Option<&str>,
    ) -> Option<ProviderInstrument> {
        let symbol = Arc::from(provider_symbol);
        match instrument_type {
            Some(InstrumentType::Equity | InstrumentType::Option) | None => {
                Some(ProviderInstrument::EquitySymbol { symbol })
            }
            Some(InstrumentType::Crypto) => Some(ProviderInstrument::CryptoSymbol { symbol }),
            Some(InstrumentType::Fx) => Some(ProviderInstrument::FxSymbol { symbol }),
            Some(InstrumentType::Metal) => Some(ProviderInstrument::MetalSymbol {
                symbol,
                quote: Cow::Owned(quote_ccy.unwrap_or("USD").to_string()),
            }),
            Some(InstrumentType::Bond) => Some(ProviderInstrument::BondIsin { isin: symbol }),
        }
    }

    fn instrument_id_from_identity(
        instrument_type: &InstrumentType,
        symbol: &str,
        exchange_mic: Option<&str>,
        quote_ccy: Option<&str>,
    ) -> Option<MarketInstrumentId> {
        match instrument_type {
            InstrumentType::Equity => Some(MarketInstrumentId::Equity {
                ticker: Arc::from(symbol),
                mic: exchange_mic.map(|mic| Cow::Owned(mic.to_string())),
            }),
            InstrumentType::Crypto => Some(MarketInstrumentId::Crypto {
                base: Arc::from(symbol),
                quote: Cow::Owned(quote_ccy?.to_string()),
            }),
            InstrumentType::Fx => Some(MarketInstrumentId::Fx {
                base: Cow::Owned(symbol.to_string()),
                quote: Cow::Owned(quote_ccy?.to_string()),
            }),
            InstrumentType::Metal => Some(MarketInstrumentId::Metal {
                code: Arc::from(symbol),
                quote: Cow::Owned(quote_ccy.unwrap_or("USD").to_string()),
            }),
            InstrumentType::Option => Some(MarketInstrumentId::Option {
                occ_symbol: Arc::from(symbol),
            }),
            InstrumentType::Bond => Some(MarketInstrumentId::Bond {
                isin: Arc::from(symbol),
            }),
        }
    }

    /// How `ResolverChain` resolves `instrument` for `provider` without stored
    /// overrides. Makes no provider request.
    fn rules_resolution(
        provider: &str,
        instrument: MarketInstrumentId,
        quote_ccy: Option<&str>,
    ) -> Option<ResolvedInstrument> {
        let context = QuoteContext {
            instrument,
            identifiers: Default::default(),
            overrides: None,
            currency_hint: quote_ccy.map(|ccy| Cow::Owned(ccy.to_string())),
            preferred_provider: Some(Cow::Owned(provider.to_string())),
            bond_metadata: None,
            custom_provider_code: None,
        };
        let provider_id: ProviderId = Cow::Owned(provider.to_string());
        ResolverChain::new().resolve(&provider_id, &context).ok()
    }

    fn provider_config_for_resolution(
        provider_id: Option<&str>,
        provider_symbol: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        canonical_symbol: Option<&str>,
        exchange_mic: Option<&str>,
        quote_ccy: Option<&str>,
    ) -> Option<serde_json::Value> {
        let provider = provider_id
            .map(str::trim)
            .filter(|provider| !provider.is_empty())?;
        let mut config = serde_json::json!({ "preferred_provider": provider });
        let default_yahoo = provider.eq_ignore_ascii_case("YAHOO");

        let (Some(provider_symbol), Some(instrument_type), Some(canonical_symbol)) =
            (provider_symbol, instrument_type, canonical_symbol)
        else {
            return (!default_yahoo).then_some(config);
        };

        let Some(instrument) = Self::instrument_id_from_identity(
            instrument_type,
            canonical_symbol,
            exchange_mic,
            quote_ccy,
        ) else {
            return (!default_yahoo).then_some(config);
        };

        let deterministic = Self::rules_resolution(provider, instrument, quote_ccy)
            .filter(|resolved| resolved.source != ResolutionSource::RulesFallback)
            .map(|resolved| resolved.instrument.to_symbol_string());

        if deterministic
            .as_deref()
            .is_some_and(|symbol| symbol.eq_ignore_ascii_case(provider_symbol))
        {
            return (!default_yahoo).then_some(config);
        }

        if let Some(provider_instrument) =
            Self::provider_instrument_from_symbol(Some(instrument_type), provider_symbol, quote_ccy)
        {
            if let Some(obj) = config.as_object_mut() {
                obj.insert(
                    "overrides".to_string(),
                    serde_json::json!({ provider: provider_instrument }),
                );
            }
            return Some(config);
        }

        (!default_yahoo).then_some(config)
    }

    /// The stored asset a listing names by its instrument key, as
    /// `get_or_create_minimal_asset` matches it. Reads only.
    fn listing_match(
        &self,
        meta: &super::assets_model::AssetMetadata,
        context_currency: Option<&str>,
    ) -> Option<Asset> {
        let key = Self::listing_key(meta, context_currency)?;
        self.asset_repository
            .find_by_instrument_key(&key)
            .ok()
            .flatten()
    }

    /// The instrument key `get_or_create_minimal_asset` looks a listing up
    /// by; two listings with one key save as one asset.
    fn listing_key(
        meta: &super::assets_model::AssetMetadata,
        context_currency: Option<&str>,
    ) -> Option<String> {
        let inferred_instrument_type = meta
            .instrument_symbol
            .as_ref()
            .filter(|s| !s.is_empty())
            .or(meta.display_code.as_ref().filter(|s| !s.is_empty()))
            .map(|_| {
                meta.instrument_type
                    .clone()
                    .unwrap_or(InstrumentType::Equity)
            });
        let canonical = canonicalize_market_identity(
            inferred_instrument_type.clone(),
            meta.instrument_symbol
                .as_deref()
                .or(meta.display_code.as_deref()),
            meta.instrument_exchange_mic.as_deref(),
            context_currency,
        );
        let sym = canonical.instrument_symbol.filter(|sym| !sym.is_empty())?;
        let instrument_type = inferred_instrument_type.unwrap_or(InstrumentType::Equity);
        let spec = AssetSpec {
            id: None,
            display_code: canonical.display_code.or(meta.display_code.clone()),
            instrument_symbol: Some(sym),
            instrument_exchange_mic: canonical
                .instrument_exchange_mic
                .or(meta.instrument_exchange_mic.clone()),
            instrument_type: Some(instrument_type),
            broker_instrument_subtype: None,
            quote_ccy: canonical
                .quote_ccy
                .unwrap_or_else(|| context_currency.unwrap_or("USD").to_string()),
            requested_quote_ccy: meta.requested_quote_ccy.clone(),
            kind: meta.kind.clone().unwrap_or(AssetKind::Investment),
            quote_mode: None,
            name: meta.name.clone(),
            provider_config: meta.provider_config.clone(),
            provider_id: meta.provider_id.clone(),
            provider_symbol: meta.provider_symbol.clone(),
            metadata: None,
        };
        spec.instrument_key()
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_quote_ccy(
        &self,
        symbol: Option<&str>,
        exchange_mic: Option<&str>,
        instrument_type: Option<&InstrumentType>,
        explicit_quote_ccy: Option<&str>,
        existing_asset_quote_ccy: Option<&str>,
        terminal_fallback: Option<&str>,
        allow_provider_lookup: bool,
    ) -> (String, QuoteCcyResolutionSource) {
        let has_deterministic_precedence = normalize_quote_ccy_code(explicit_quote_ccy).is_some()
            || normalize_quote_ccy_code(existing_asset_quote_ccy).is_some();
        let provider_quote_ccy = if allow_provider_lookup && !has_deterministic_precedence {
            if let Some(sym) = symbol.map(str::trim).filter(|s| !s.is_empty()) {
                self.quote_service
                    .resolve_symbol_quote(sym, exchange_mic, instrument_type, None, None, None)
                    .await
                    .ok()
                    .and_then(|q| q.currency)
            } else {
                None
            }
        } else {
            None
        };

        resolve_quote_ccy_precedence(
            explicit_quote_ccy,
            existing_asset_quote_ccy,
            provider_quote_ccy.as_deref(),
            exchange_mic.and_then(mic_to_currency),
            terminal_fallback,
        )
        .unwrap_or_else(|| {
            (
                terminal_fallback.unwrap_or("USD").to_string(),
                QuoteCcyResolutionSource::TerminalFallback,
            )
        })
    }

    fn should_refresh_market_quote_ccy_on_mic_change(
        quote_mode: QuoteMode,
        payload_quote_ccy: Option<&str>,
        payload_exchange_mic: Option<&str>,
        existing_exchange_mic: Option<&str>,
    ) -> bool {
        quote_mode == QuoteMode::Market
            && payload_quote_ccy.is_none()
            && Self::normalize_exchange_mic(payload_exchange_mic)
                != Self::normalize_exchange_mic(existing_exchange_mic)
    }

    fn expected_market_quote_ccy(
        instrument_type: Option<&InstrumentType>,
        quote_mode: QuoteMode,
        exchange_mic: Option<&str>,
    ) -> Option<String> {
        if quote_mode != QuoteMode::Market {
            return None;
        }

        match instrument_type {
            Some(InstrumentType::Equity | InstrumentType::Option | InstrumentType::Metal) => {
                exchange_mic
                    .and_then(mic_to_currency)
                    .map(|ccy| ccy.to_string())
            }
            _ => None,
        }
    }

    fn metadata_identifier<'a>(
        metadata: Option<&'a serde_json::Value>,
        key: &str,
    ) -> Option<&'a str> {
        metadata
            .and_then(|m| m.get("identifiers"))
            .and_then(|v| v.as_object())
            .and_then(|ids| ids.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Pricing inputs a user can edit on a bond spec. A change here alters every
    /// price the calculated provider would derive, so the provider binding has
    /// to be re-resolved. Note this only re-resolves and refetches the recent
    /// window: older calculated quotes keep the previous specification.
    fn bond_pricing_inputs(
        metadata: Option<&serde_json::Value>,
    ) -> (
        Option<&serde_json::Value>,
        Option<&serde_json::Value>,
        Option<&serde_json::Value>,
    ) {
        let bond = metadata.and_then(|m| m.get("bond"));
        (
            bond.and_then(|b| b.get("maturityDate")),
            bond.and_then(|b| b.get("couponRate")),
            bond.and_then(|b| b.get("couponFrequency")),
        )
    }

    fn should_reset_sync_state_after_profile_change(before: &Asset, after: &Asset) -> bool {
        let is_bond = before.is_bond() || after.is_bond();
        before.quote_mode != after.quote_mode
            || before.quote_ccy != after.quote_ccy
            || before.instrument_type != after.instrument_type
            || before.instrument_symbol != after.instrument_symbol
            || before.instrument_exchange_mic != after.instrument_exchange_mic
            || before.provider_config != after.provider_config
            || (is_bond
                && Self::metadata_identifier(before.metadata.as_ref(), "isin")
                    != Self::metadata_identifier(after.metadata.as_ref(), "isin"))
            || (is_bond
                && Self::bond_pricing_inputs(before.metadata.as_ref())
                    != Self::bond_pricing_inputs(after.metadata.as_ref()))
    }

    /// Creates a new AssetService instance
    pub fn new(
        asset_repository: Arc<dyn AssetRepositoryTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
    ) -> Result<Self> {
        Ok(Self {
            quote_service,
            asset_repository,
            taxonomy_service: None,
            event_sink: Arc::new(NoOpDomainEventSink),
        })
    }

    /// Creates a new AssetService instance with taxonomy service for auto-classification
    pub fn with_taxonomy_service(
        asset_repository: Arc<dyn AssetRepositoryTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
        taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
    ) -> Result<Self> {
        Ok(Self {
            quote_service,
            asset_repository,
            taxonomy_service: Some(taxonomy_service),
            event_sink: Arc::new(NoOpDomainEventSink),
        })
    }

    /// Sets the domain event sink for this service.
    ///
    /// Events are emitted after successful asset mutations.
    pub fn with_event_sink(mut self, event_sink: Arc<dyn DomainEventSink>) -> Self {
        self.event_sink = event_sink;
        self
    }

    /// Auto-classify a single newly created asset (instrument_type + asset_class).
    async fn classify_new_asset(
        &self,
        asset_id: &str,
        instrument_type: Option<&InstrumentType>,
        instrument_type_label: Option<&str>,
        name: Option<&str>,
        kind: &AssetKind,
    ) {
        if let Some(taxonomy_service) = &self.taxonomy_service {
            let classifier = AutoClassificationService::new(Arc::clone(taxonomy_service));
            classifier
                .classify_new_asset(asset_id, instrument_type, instrument_type_label, name, kind)
                .await;
        }
    }

    /// Builds a NewAsset from an AssetSpec without any I/O.
    fn new_asset_from_spec(&self, spec: &AssetSpec) -> NewAsset {
        let canonical = canonicalize_market_identity(
            spec.instrument_type.clone(),
            spec.instrument_symbol
                .as_deref()
                .or(spec.display_code.as_deref()),
            spec.instrument_exchange_mic.as_deref(),
            Some(spec.quote_ccy.as_str()),
        );

        let quote_mode = spec
            .quote_mode
            .unwrap_or_else(|| Self::default_quote_mode_for_kind(&spec.kind));

        let resolved_mic = canonical
            .instrument_exchange_mic
            .clone()
            .or(spec.instrument_exchange_mic.clone());
        let fallback_quote_ccy = canonical
            .quote_ccy
            .clone()
            .unwrap_or_else(|| spec.quote_ccy.clone());
        let resolved_quote_ccy = if fallback_quote_ccy.trim().is_empty() {
            Self::expected_market_quote_ccy(
                spec.instrument_type.as_ref(),
                quote_mode,
                resolved_mic.as_deref(),
            )
            .unwrap_or(fallback_quote_ccy)
        } else {
            fallback_quote_ccy
        };

        let provider_config = spec.provider_config.clone().or_else(|| match quote_mode {
            QuoteMode::Market => Self::provider_config_for_resolution(
                spec.provider_id.as_deref(),
                spec.provider_symbol.as_deref(),
                spec.instrument_type.as_ref(),
                canonical
                    .instrument_symbol
                    .as_deref()
                    .or(spec.instrument_symbol.as_deref()),
                resolved_mic.as_deref(),
                Some(resolved_quote_ccy.as_str()),
            )
            .or_else(|| {
                Self::inferred_provider_config(
                    quote_mode,
                    spec.instrument_type.as_ref(),
                    canonical
                        .instrument_symbol
                        .as_deref()
                        .or(spec.instrument_symbol.as_deref()),
                    resolved_mic.as_deref(),
                )
            }),
            QuoteMode::Manual => None,
        });

        let resolved_symbol = canonical
            .instrument_symbol
            .clone()
            .or(spec.instrument_symbol.clone());
        let metadata = spec.metadata.clone().or_else(|| {
            super::build_asset_metadata(
                spec.instrument_type.as_ref(),
                resolved_symbol.as_deref().unwrap_or(""),
            )
        });

        NewAsset {
            id: spec.id.clone(),
            kind: spec.kind.clone(),
            name: spec.name.clone(),
            display_code: canonical.display_code.or(spec.display_code.clone()),
            quote_mode,
            quote_ccy: resolved_quote_ccy,
            instrument_type: spec.instrument_type.clone(),
            instrument_symbol: resolved_symbol,
            instrument_exchange_mic: resolved_mic,
            provider_config,
            provider_id: spec.provider_id.clone(),
            provider_symbol: spec.provider_symbol.clone(),
            is_active: true,
            metadata,
            ..Default::default()
        }
    }
}

impl AssetService {
    /// The profile `update_asset_profile` would store for `payload`: the
    /// market identity canonicalized, and another asset that already has the
    /// updated identity, which makes the update fail.
    fn normalize_profile_update(
        &self,
        existing_asset: &Asset,
        mut payload: UpdateAssetProfile,
    ) -> Result<AssetProfileUpdatePreview> {
        let mut conflicting_asset = None;
        let effective_quote_mode = payload.quote_mode.unwrap_or(existing_asset.quote_mode);

        // `Some(None)` clears the exchange; a blank MIC is treated as absent.
        let requested_exchange_mic: Option<Option<String>> =
            match payload.instrument_exchange_mic.take() {
                Some(Some(mic)) => normalized_lookup_key(&mic).map(Some),
                Some(None) => Some(None),
                None => None,
            };
        payload.instrument_exchange_mic = requested_exchange_mic.clone();
        let effective_exchange_mic = match &requested_exchange_mic {
            Some(mic) => mic.as_deref(),
            None => existing_asset.instrument_exchange_mic.as_deref(),
        };

        let effective_instrument_type = payload
            .instrument_type
            .clone()
            .or(existing_asset.instrument_type.clone());

        if effective_instrument_type.is_some() {
            let should_refresh_quote_ccy = Self::should_refresh_market_quote_ccy_on_mic_change(
                effective_quote_mode,
                payload.quote_ccy.as_deref(),
                requested_exchange_mic.clone().flatten().as_deref(),
                existing_asset.instrument_exchange_mic.as_deref(),
            );

            let identity_symbol = payload
                .instrument_symbol
                .as_deref()
                .or(payload.display_code.as_deref())
                .or(existing_asset.instrument_symbol.as_deref())
                .or(existing_asset.display_code.as_deref());
            let mut canonical = canonicalize_market_identity(
                effective_instrument_type.clone(),
                identity_symbol,
                effective_exchange_mic,
                if should_refresh_quote_ccy {
                    None
                } else {
                    payload
                        .quote_ccy
                        .as_deref()
                        .or(Some(existing_asset.quote_ccy.as_str()))
                },
            );
            if requested_exchange_mic == Some(None)
                && matches!(
                    effective_instrument_type,
                    Some(InstrumentType::Equity | InstrumentType::Option | InstrumentType::Metal)
                )
            {
                // A cleared exchange names no venue, so a trailing `.X` stays
                // on the ticker rather than becoming one: `ZAAA.F` on Cboe
                // Canada is a share class, not a Frankfurt listing. Only these
                // types read a suffix as a venue.
                let symbol = identity_symbol.and_then(normalized_lookup_key);
                canonical.instrument_symbol = symbol.clone();
                canonical.display_code = symbol;
                canonical.instrument_exchange_mic = None;
            }

            let requested_symbol = payload.instrument_symbol.as_deref().or_else(|| {
                payload.display_code.as_deref().filter(|code| {
                    normalized_lookup_key(code)
                        != existing_asset
                            .display_code
                            .as_deref()
                            .and_then(normalized_lookup_key)
                })
            });
            let symbol_changed = requested_symbol.is_some_and(|symbol| {
                normalized_lookup_key(symbol)
                    != existing_asset
                        .instrument_symbol
                        .as_deref()
                        .or(existing_asset.display_code.as_deref())
                        .and_then(normalized_lookup_key)
            });
            let exchange_changed = requested_exchange_mic.as_ref().is_some_and(|mic| {
                mic.as_deref().and_then(normalized_lookup_key)
                    != existing_asset
                        .instrument_exchange_mic
                        .as_deref()
                        .and_then(normalized_lookup_key)
            });
            let identity_changed = symbol_changed
                || exchange_changed
                || effective_instrument_type != existing_asset.instrument_type
                || (matches!(
                    effective_instrument_type,
                    Some(InstrumentType::Crypto | InstrumentType::Fx)
                ) && payload.quote_ccy.as_deref().is_some_and(|ccy| {
                    normalized_lookup_key(ccy) != normalized_lookup_key(&existing_asset.quote_ccy)
                }));

            if !identity_changed {
                // Name, notes, and provider edits must not silently rekey a
                // legacy asset, including rows the migration skipped on collision.
                canonical.instrument_symbol = existing_asset.instrument_symbol.clone();
                canonical.display_code = payload
                    .display_code
                    .clone()
                    .or(existing_asset.display_code.clone());
                canonical.instrument_exchange_mic = existing_asset.instrument_exchange_mic.clone();
                if matches!(
                    effective_instrument_type,
                    Some(InstrumentType::Crypto | InstrumentType::Fx)
                ) {
                    canonical.quote_ccy = Some(existing_asset.quote_ccy.clone());
                    payload.quote_ccy = Some(existing_asset.quote_ccy.clone());
                }
            }

            payload.instrument_symbol = canonical
                .instrument_symbol
                .or(payload.instrument_symbol.clone());
            payload.display_code = canonical.display_code.or(payload.display_code.clone());
            payload.instrument_exchange_mic = canonical
                .instrument_exchange_mic
                .map(Some)
                .or(requested_exchange_mic);
            if effective_quote_mode == QuoteMode::Market {
                payload.quote_ccy = canonical.quote_ccy.or(payload.quote_ccy.clone());
            }

            if identity_changed {
                if let (Some(symbol), Some(instrument_type)) = (
                    payload.instrument_symbol.as_ref(),
                    effective_instrument_type.as_ref(),
                ) {
                    // Match SQLite's generated key from the exact values that
                    // update_profile will store; manual quote currencies are not normalized.
                    let prefix = format!("{}:{}", instrument_type.as_db_str(), symbol);
                    let key = match instrument_type {
                        InstrumentType::Crypto | InstrumentType::Fx => format!(
                            "{}/{}",
                            prefix,
                            payload
                                .quote_ccy
                                .as_deref()
                                .unwrap_or(&existing_asset.quote_ccy)
                        ),
                        _ => match payload.instrument_exchange_mic.as_ref().map_or(
                            existing_asset.instrument_exchange_mic.as_deref(),
                            Option::as_deref,
                        ) {
                            Some(mic) => format!("{prefix}@{mic}"),
                            None => prefix,
                        },
                    };
                    conflicting_asset = self
                        .asset_repository
                        .find_by_instrument_key(&key)?
                        .filter(|asset| asset.id != existing_asset.id);
                }
            }
        }

        Ok(AssetProfileUpdatePreview {
            profile: payload,
            conflicting_asset,
        })
    }

    async fn retain_bond_isin(&self, asset_id: &str, isin: &str) -> Result<Asset> {
        let asset = self.asset_repository.get_by_id(asset_id)?;
        let stored =
            BondIdentityClaims::new(asset.instrument_symbol.as_deref(), asset.metadata.as_ref());
        let incoming = BondIdentityClaims::new(Some(isin), None);
        if !asset.is_bond()
            || stored.unique_group().is_none()
            || stored.unique_group() != incoming.unique_group()
            || stored.isins.iter().any(|old| old != isin)
            || Self::metadata_identifier(asset.metadata.as_ref(), "isin")
                .is_some_and(|stored_isin| crate::utils::isin::parse_isin(stored_isin).is_ok())
        {
            return Ok(asset);
        }
        let mut metadata = asset
            .metadata
            .clone()
            .unwrap_or_else(|| serde_json::json!({}));
        let Some(root) = metadata.as_object_mut() else {
            return Ok(asset);
        };
        let identifiers = root
            .entry("identifiers")
            .or_insert_with(|| serde_json::json!({}));
        if identifiers.is_null() {
            *identifiers = serde_json::json!({});
        }
        let Some(identifiers) = identifiers.as_object_mut() else {
            return Ok(asset);
        };
        identifiers.insert("isin".into(), serde_json::json!(isin));
        self.update_asset_profile(
            asset_id,
            UpdateAssetProfile::metadata_only(&asset, metadata),
        )
        .await
    }

    /// Merges the provider profile into the asset without emitting an event.
    async fn enrich_asset_profile_silent(&self, asset_id: &str) -> Result<AssetEnrichmentOutcome> {
        // Get the existing asset
        let existing_asset = self.asset_repository.get_by_id(asset_id)?;

        // Skip enrichment for assets that don't need market data
        if existing_asset.quote_mode != QuoteMode::Market {
            debug!(
                "Skipping enrichment for asset {} - quote mode is {:?}",
                asset_id, existing_asset.quote_mode
            );
            return Ok(AssetEnrichmentOutcome {
                asset: existing_asset,
                multiplier_changed: false,
            });
        }
        // Option contracts are classified when created, and keep the broker's
        // name and multiplier. A provider profile adds nothing for them, and
        // every new contract would cost a request (a failed one once expired).
        if existing_asset.instrument_type == Some(InstrumentType::Option) {
            debug!("Skipping enrichment for option asset {}", asset_id);
            return Ok(AssetEnrichmentOutcome {
                asset: existing_asset,
                multiplier_changed: false,
            });
        }

        // Fetch profile from provider using the asset (resolver handles exchange suffix)
        debug!(
            "Fetching profile for asset {} (display_code: {:?}, exchange: {:?})",
            asset_id, existing_asset.display_code, existing_asset.instrument_exchange_mic
        );

        let provider_profile = self
            .quote_service
            .get_asset_profile(&existing_asset)
            .await?;
        // User edits can happen during the network request. Merge missing terms into
        // the latest asset, and discard results if its identity or mode changed.
        let latest_asset = self.asset_repository.get_by_id(asset_id)?;
        if latest_asset.instrument_type != existing_asset.instrument_type
            || latest_asset.instrument_symbol != existing_asset.instrument_symbol
            || latest_asset.quote_mode != existing_asset.quote_mode
            || latest_asset.to_instrument_id() != existing_asset.to_instrument_id()
            || latest_asset.provider_config != existing_asset.provider_config
        {
            return Err(Error::Asset(
                "Asset changed during enrichment; retry with its current identity".into(),
            ));
        }
        let quote_ccy_at_request = existing_asset.quote_ccy.clone();
        let existing_asset = latest_asset;
        let old_multiplier = existing_asset.contract_multiplier();

        // Derive instrument_type from provider's asset_type if not already set
        let updated_instrument_type = if existing_asset.instrument_type.is_none() {
            provider_profile
                .asset_type
                .as_ref()
                .and_then(|t| parse_instrument_type_from_provider(t))
        } else {
            None
        };

        // Build provider profile metadata for storage
        let mut profile_metadata = serde_json::Map::new();
        if let Some(ref sectors) = provider_profile.sectors {
            profile_metadata.insert(
                "sectors".to_string(),
                serde_json::Value::String(sectors.clone()),
            );
        }
        if let Some(ref industry) = provider_profile.industry {
            profile_metadata.insert(
                "industry".to_string(),
                serde_json::Value::String(industry.clone()),
            );
        }
        if let Some(ref countries) = provider_profile.countries {
            profile_metadata.insert(
                "countries".to_string(),
                serde_json::Value::String(countries.clone()),
            );
        }
        if let Some(ref asset_type) = provider_profile.asset_type {
            profile_metadata.insert(
                "quoteType".to_string(),
                serde_json::Value::String(asset_type.clone()),
            );
        }
        if let Some(ref url) = provider_profile.url {
            profile_metadata.insert(
                "website".to_string(),
                serde_json::Value::String(url.clone()),
            );
        }
        if let Some(market_cap) = provider_profile.market_cap {
            profile_metadata.insert("marketCap".to_string(), serde_json::json!(market_cap));
        }
        if let Some(pe_ratio) = provider_profile.pe_ratio {
            profile_metadata.insert("peRatio".to_string(), serde_json::json!(pe_ratio));
        }
        if let Some(dividend_yield) = provider_profile.dividend_yield {
            profile_metadata.insert(
                "dividendYield".to_string(),
                serde_json::json!(dividend_yield),
            );
        }
        if let Some(week_52_high) = provider_profile.week_52_high {
            profile_metadata.insert("week52High".to_string(), serde_json::json!(week_52_high));
        }
        if let Some(week_52_low) = provider_profile.week_52_low {
            profile_metadata.insert("week52Low".to_string(), serde_json::json!(week_52_low));
        }

        // Merge with existing metadata (preserving any non-profile fields like OptionSpec)
        let mut updated_metadata = if profile_metadata.is_empty() {
            existing_asset.metadata.clone()
        } else {
            let mut merged = match &existing_asset.metadata {
                Some(existing) => match existing.as_object() {
                    Some(obj) => obj.clone(),
                    None => serde_json::Map::new(),
                },
                None => serde_json::Map::new(),
            };
            merged.insert(
                "profile".to_string(),
                serde_json::Value::Object(profile_metadata),
            );
            Some(serde_json::Value::Object(merged))
        };

        if existing_asset.is_bond() {
            if let Some(bond) = &provider_profile.bond {
                merge_bond_profile(
                    existing_asset.instrument_symbol.as_deref(),
                    &mut updated_metadata,
                    bond,
                )?;
            }
        }

        let effective_instrument_type = updated_instrument_type
            .clone()
            .or(existing_asset.instrument_type.clone());
        let canonical = canonicalize_market_identity(
            effective_instrument_type,
            existing_asset
                .instrument_symbol
                .as_deref()
                .or(existing_asset.display_code.as_deref()),
            existing_asset.instrument_exchange_mic.as_deref(),
            Some(provider_profile.currency.as_str()),
        );
        // `canonical` holds the listing's currency when Yahoo gave it, else the
        // exchange's. It only fixes the unit, and takes pence back to pounds only
        // when Yahoo says so: CSPX on XLON trades in USD and stays USD. Yahoo's
        // search fallback names no currency, so the unit stays as it is; Yahoo's
        // quotes carry their own.
        let provider_currency_empty = provider_profile.currency.trim().is_empty();
        let unit_unknown =
            provider_currency_empty && provider_profile.data_source == DATA_SOURCE_YAHOO;
        let resolved_quote_ccy = canonical
            .quote_ccy
            .filter(|_| quote_ccy_at_request == existing_asset.quote_ccy)
            .filter(|_| {
                !provider_currency_empty
                    || get_normalization_rule(&existing_asset.quote_ccy).is_none()
            })
            .filter(|ccy| {
                existing_asset.quote_ccy.trim().is_empty()
                    || !unit_unknown
                        && normalize_currency_code(ccy).eq_ignore_ascii_case(
                            normalize_currency_code(&existing_asset.quote_ccy),
                        )
            })
            .unwrap_or_else(|| existing_asset.quote_ccy.clone());

        // Build profile update from provider data
        let mut update = UpdateAssetProfile {
            display_code: existing_asset.display_code.clone(),
            name: provider_profile.name.or(existing_asset.name.clone()),
            notes: existing_asset.notes.clone().unwrap_or_default(),
            kind: None,
            quote_mode: Some(existing_asset.quote_mode),
            quote_ccy: Some(resolved_quote_ccy),
            instrument_type: updated_instrument_type,
            instrument_symbol: None,
            instrument_exchange_mic: None,
            provider_config: existing_asset.provider_config.clone(),
            metadata: updated_metadata,
        };

        // Update notes with description if notes is empty and provider has notes
        if update.notes.is_empty() {
            if let Some(ref notes) = provider_profile.notes {
                update.notes = notes.clone();
            }
        }

        debug!(
            "Enriching asset {} with provider profile: instrument_type={:?}, name={:?}, sectors={:?}, industry={:?}, countries={:?}, asset_type={:?}",
            asset_id, update.instrument_type, update.name, provider_profile.sectors, provider_profile.industry, provider_profile.countries, provider_profile.asset_type
        );

        let updated_asset = self
            .asset_repository
            .update_profile(asset_id, update)
            .await?;

        // Auto-classify asset based on provider profile data
        if let Some(taxonomy_service) = &self.taxonomy_service {
            let classification_input =
                ClassificationInput::from_provider_profile(ProviderProfileClassification {
                    quote_type: provider_profile.asset_type.as_deref(),
                    name: updated_asset.name.as_deref(),
                    sectors_json: provider_profile.sectors.as_deref(),
                    classes_json: provider_profile.classes.as_deref(),
                    countries_json: provider_profile.countries.as_deref(),
                    exchange_mic: existing_asset.instrument_exchange_mic.as_deref(),
                    ..Default::default()
                });

            let auto_classifier = AutoClassificationService::new(Arc::clone(taxonomy_service));
            match auto_classifier
                .classify_asset(asset_id, &classification_input)
                .await
            {
                Ok(result) => {
                    info!(
                        "Auto-classified asset {}: type={:?}, sectors={:?}, region={:?}",
                        asset_id, result.security_type, result.sectors, result.region
                    );
                }
                Err(e) => {
                    debug!("Auto-classification failed for {}: {}", asset_id, e);
                }
            }
        }

        let multiplier_changed = old_multiplier != updated_asset.contract_multiplier();
        Ok(AssetEnrichmentOutcome {
            asset: updated_asset,
            multiplier_changed,
        })
    }
}

// Implement the service trait
#[async_trait::async_trait]
impl AssetServiceTrait for AssetService {
    async fn resolve_import_asset_inputs(
        &self,
        inputs: Vec<AssetResolutionInput>,
    ) -> Result<Vec<AssetResolutionOutput>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }

        let local_index = AssetResolutionLocalIndex::new(self.get_assets()?);
        let bond_specs: Vec<_> = inputs
            .iter()
            .filter(|input| input.instrument_type == Some(InstrumentType::Bond))
            .map(|input| {
                let symbol = if input.source_symbol.trim().is_empty() {
                    input.isin.clone().unwrap_or_default()
                } else {
                    input.source_symbol.clone()
                };
                let mut spec = AssetSpec::market_instrument(
                    symbol.clone(),
                    symbol,
                    None,
                    InstrumentType::Bond,
                    input.account_currency.clone(),
                );
                spec.id = input.asset_id.clone();
                spec.metadata = input
                    .isin
                    .as_ref()
                    .map(|isin| serde_json::json!({"identifiers": {"isin": isin}}));
                spec
            })
            .collect();
        let bond_resolutions = resolve_bond_aliases(&bond_specs, &local_index.assets);
        let matched_bond_isins: HashMap<_, _> = bond_resolutions
            .iter()
            .filter_map(BondAliasResolution::matched_isin)
            .map(|(id, isin)| (id.to_string(), isin.to_string()))
            .collect();
        let bond_ids: HashMap<_, _> = inputs
            .iter()
            .filter(|input| input.instrument_type == Some(InstrumentType::Bond))
            .zip(bond_resolutions)
            .map(|(input, resolution)| (input.key.clone(), resolution.asset_id))
            .collect();
        let mut outputs = Vec::with_capacity(inputs.len());

        for input in inputs {
            let source_symbol = input.source_symbol.trim().to_string();
            let resolution_symbol = if source_symbol.is_empty() {
                input
                    .isin
                    .as_deref()
                    .map(str::trim)
                    .filter(|isin| !isin.is_empty())
                    .unwrap_or_default()
                    .to_string()
            } else {
                source_symbol.clone()
            };
            let terminal_currency = input
                .activity_currency
                .as_deref()
                .map(str::trim)
                .filter(|currency| !currency.is_empty())
                .or_else(|| {
                    let account_currency = input.account_currency.trim();
                    (!account_currency.is_empty()).then_some(account_currency)
                })
                .unwrap_or("USD")
                .to_string();

            if resolution_symbol.is_empty() {
                outputs.push(AssetResolutionOutput {
                    key: input.key,
                    source_symbol,
                    ..Default::default()
                });
                continue;
            }

            // The venue the caller supplied decides whether a trailing `.X` is an
            // exchange suffix or part of the ticker. A broker sending `ZAAA.F` with
            // Cboe Canada means the hedged unit class, not a Frankfurt listing, and
            // stripping the class resolves quotes for a different fund entirely.
            let submitted_exchange_mic = input
                .exchange_mic
                .as_deref()
                .map(str::trim)
                .filter(|mic| !mic.is_empty())
                .map(canonicalize_exchange_mic);
            let (base_symbol, suffix_mic) = parse_symbol_with_known_exchange(
                &resolution_symbol,
                submitted_exchange_mic.as_deref(),
            );
            let has_import_market_hint = submitted_exchange_mic.is_some() || suffix_mic.is_some();
            let mut exchange_mic =
                submitted_exchange_mic.or_else(|| suffix_mic.map(str::to_string));
            let instrument_type_input = input.instrument_type.clone();
            let (inferred_kind, inferred_instrument_type) =
                Self::parse_asset_kind_input(base_symbol, exchange_mic.as_deref());
            let local_instrument_type = instrument_type_input
                .clone()
                .or_else(|| inferred_instrument_type.clone());
            let local_is_crypto = local_instrument_type.as_ref() == Some(&InstrumentType::Crypto);
            let local_is_non_security = matches!(
                local_instrument_type.as_ref(),
                Some(InstrumentType::Crypto | InstrumentType::Fx)
            );
            let local_is_option = local_instrument_type.as_ref() == Some(&InstrumentType::Option);
            let local_exchange_mic = if local_is_non_security || local_is_option {
                None
            } else {
                exchange_mic.clone()
            };
            let local_canonical_symbol =
                Self::import_canonical_symbol(base_symbol, local_instrument_type.as_ref(), None);
            let local_pair_quote_ccy = if local_is_crypto {
                parse_crypto_pair_symbol(base_symbol).map(|(_, quote)| quote)
            } else {
                None
            };
            let local_quote_ccy = input
                .quote_ccy
                .as_deref()
                .or(local_pair_quote_ccy.as_deref())
                .or(Some(&terminal_currency));
            let local_match_quote_ccy = input
                .quote_ccy
                .as_deref()
                .or(local_pair_quote_ccy.as_deref())
                .or(input
                    .activity_currency
                    .as_deref()
                    .map(str::trim)
                    .filter(|ccy| !ccy.is_empty()))
                .or_else(|| {
                    let account_currency = input.account_currency.trim();
                    (!account_currency.is_empty()).then_some(account_currency)
                });

            let bond_match = if input.instrument_type == Some(InstrumentType::Bond) {
                local_index.find_by_id(bond_ids.get(&input.key).and_then(|id| id.as_deref()))
            } else {
                None
            };
            let has_bond_identifier = input.instrument_type == Some(InstrumentType::Bond)
                && [Some(resolution_symbol.as_str()), input.isin.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|symbol| {
                        !BondIdentityClaims::new(Some(symbol), None)
                            .groups
                            .is_empty()
                    });
            let local_existing_asset = if has_bond_identifier {
                bond_match
            } else {
                local_index.find_for_import_input(
                    input.asset_id.as_deref(),
                    input.isin.as_deref(),
                    &resolution_symbol,
                    &local_canonical_symbol,
                    local_exchange_mic.as_deref(),
                    local_instrument_type.as_ref(),
                    local_match_quote_ccy,
                )
            };
            if let Some(asset) = local_existing_asset {
                let canonical_symbol = matched_bond_isins
                    .get(&asset.id)
                    .cloned()
                    .or_else(|| asset.instrument_symbol.clone())
                    .or_else(|| asset.display_code.clone())
                    .unwrap_or_else(|| local_canonical_symbol.clone());
                let exchange_mic = asset
                    .instrument_exchange_mic
                    .clone()
                    .or_else(|| local_exchange_mic.clone());
                let instrument_type = asset
                    .instrument_type
                    .clone()
                    .or_else(|| local_instrument_type.clone());
                let kind = asset.kind.clone();
                let quote_ccy = asset.quote_ccy.clone();
                let provider_id = asset.preferred_provider();
                let provider_config = asset.provider_config.clone();
                let review_symbol = Self::import_asset_review_symbol(
                    &canonical_symbol,
                    exchange_mic.as_deref(),
                    instrument_type.as_ref(),
                );
                let name = asset
                    .name
                    .clone()
                    .or_else(|| Some(canonical_symbol.clone()));

                outputs.push(AssetResolutionOutput {
                    key: input.key,
                    source_symbol,
                    canonical_symbol: Some(canonical_symbol),
                    exchange_mic,
                    quote_ccy: Some(quote_ccy),
                    instrument_type,
                    kind: Some(kind),
                    provider_id,
                    provider_symbol: None,
                    provider_config,
                    review_symbol,
                    existing_asset_id: Some(asset.id),
                    quote_ccy_source: Some(QuoteCcyResolutionSource::ExistingAsset),
                    name,
                    draft: None,
                    resolves_without_exchange: false,
                });
                continue;
            }

            let provider_selection_constraints = ImportProviderSelectionConstraints {
                source_symbol: &resolution_symbol,
                canonical_symbol: &local_canonical_symbol,
                exchange_mic: exchange_mic.as_deref(),
                quote_ccy: local_quote_ccy,
                instrument_type: local_instrument_type.as_ref(),
                instrument_type_is_explicit: instrument_type_input.is_some(),
                require_exact_provider_symbol: input
                    .provider_symbol
                    .as_deref()
                    .map(str::trim)
                    .is_none_or(str::is_empty)
                    && exchange_mic.is_none()
                    && has_unrecognized_dotted_suffix(&resolution_symbol),
            };
            let mut provider_result = None;
            for search_symbol in Self::import_provider_search_symbols(
                &resolution_symbol,
                &local_canonical_symbol,
                exchange_mic.as_deref(),
                local_quote_ccy,
                local_instrument_type.as_ref(),
            ) {
                provider_result = self
                    .quote_service
                    .search_symbol_with_currency(&search_symbol, Some(&terminal_currency))
                    .await
                    .ok()
                    .and_then(|results| {
                        Self::select_provider_result_for_import(
                            results,
                            &search_symbol,
                            &provider_selection_constraints,
                        )
                    });
                if provider_result.is_some() {
                    break;
                }
            }

            if exchange_mic.is_none() {
                exchange_mic = provider_result.as_ref().and_then(|result| {
                    result
                        .canonical_exchange_mic
                        .clone()
                        .or_else(|| result.exchange_mic.clone())
                });
            }

            let mut instrument_type = instrument_type_input
                .clone()
                .or_else(|| {
                    Self::import_provider_instrument_type(
                        provider_result.as_ref(),
                        exchange_mic.as_deref(),
                    )
                })
                .or(inferred_instrument_type);
            let mut kind = instrument_type_input
                .as_ref()
                .map(Self::kind_from_instrument_type)
                .unwrap_or(inferred_kind);

            let is_crypto = instrument_type.as_ref() == Some(&InstrumentType::Crypto);
            let is_non_security = matches!(
                instrument_type.as_ref(),
                Some(InstrumentType::Crypto | InstrumentType::Fx)
            );
            let is_option = instrument_type.as_ref() == Some(&InstrumentType::Option);
            if is_non_security || is_option {
                exchange_mic = None;
            }

            let provider_canonical_symbol = provider_result
                .as_ref()
                .and_then(|result| result.canonical_symbol.clone());
            let mut canonical_symbol = Self::import_canonical_symbol(
                base_symbol,
                instrument_type.as_ref(),
                provider_canonical_symbol,
            );
            let pair_quote_ccy = if is_crypto {
                parse_crypto_pair_symbol(base_symbol).map(|(_, quote)| quote)
            } else {
                None
            };
            let existing_asset = local_index.find_by_identity(
                &canonical_symbol,
                exchange_mic.as_deref(),
                instrument_type.as_ref(),
                input.quote_ccy.as_deref().or(pair_quote_ccy.as_deref()),
            );
            let existing_asset_id = existing_asset.as_ref().map(|asset| asset.id.clone());
            if let Some(asset) = existing_asset.as_ref() {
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
                kind = asset.kind.clone();
            }
            let existing_quote_ccy = existing_asset
                .as_ref()
                .map(|asset| asset.quote_ccy.as_str());

            let explicit_quote_ccy = input.quote_ccy.as_deref().or(pair_quote_ccy.as_deref());
            let activity_quote_ccy = if has_import_market_hint {
                input
                    .activity_currency
                    .as_deref()
                    .map(str::trim)
                    .filter(|currency| !currency.is_empty())
            } else {
                None
            };
            let provider_quote_ccy = provider_result
                .as_ref()
                .and_then(|result| result.currency.as_deref());
            let (quote_ccy, quote_ccy_source) = resolve_import_quote_ccy_precedence(
                explicit_quote_ccy,
                existing_quote_ccy,
                activity_quote_ccy,
                provider_quote_ccy,
                exchange_mic.as_deref().and_then(mic_to_currency),
                Some(&terminal_currency),
            )
            .unwrap_or_else(|| {
                (
                    terminal_currency.clone(),
                    QuoteCcyResolutionSource::TerminalFallback,
                )
            });

            let quote_mode = input.quote_mode.unwrap_or(QuoteMode::Market);
            let provider_id = input.provider_id.clone().or_else(|| {
                provider_result.as_ref().and_then(|result| {
                    result
                        .provider_id
                        .clone()
                        .or_else(|| result.data_source.clone())
                })
            });
            let provider_symbol = input.provider_symbol.clone().or_else(|| {
                provider_result.as_ref().and_then(|result| {
                    result
                        .provider_symbol
                        .clone()
                        .or_else(|| Some(result.symbol.clone()))
                })
            });
            let provider_config = match quote_mode {
                QuoteMode::Market => Self::provider_config_for_resolution(
                    provider_id.as_deref(),
                    provider_symbol.as_deref(),
                    instrument_type.as_ref(),
                    Some(canonical_symbol.as_str()),
                    exchange_mic.as_deref(),
                    Some(quote_ccy.as_str()),
                )
                .or_else(|| {
                    Self::inferred_provider_config(
                        quote_mode,
                        instrument_type.as_ref(),
                        Some(canonical_symbol.as_str()),
                        exchange_mic.as_deref(),
                    )
                }),
                QuoteMode::Manual => None,
            };
            let review_symbol = Self::import_asset_review_symbol(
                &canonical_symbol,
                exchange_mic.as_deref(),
                instrument_type.as_ref(),
            );
            let name = existing_asset
                .as_ref()
                .and_then(|asset| asset.name.clone())
                .or_else(|| {
                    provider_result
                        .as_ref()
                        .map(|result| result.long_name.clone())
                        .filter(|name| !name.trim().is_empty())
                })
                .or_else(|| {
                    input
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                })
                .or_else(|| Some(canonical_symbol.clone()));

            // The provider's quote type classifies the new asset only while it maps to
            // the instrument type chosen here, not to a type taken from elsewhere.
            let instrument_type_label = provider_result
                .as_ref()
                .filter(|result| {
                    instrument_type.is_some()
                        && InstrumentType::from_external_str(&result.quote_type) == instrument_type
                })
                .map(|result| result.quote_type.clone());
            let draft = if existing_asset_id.is_none() {
                Some(NewAsset {
                    id: None,
                    kind: kind.clone(),
                    name: name.clone(),
                    display_code: Some(canonical_symbol.clone()),
                    is_active: true,
                    quote_mode,
                    quote_ccy: quote_ccy.clone(),
                    instrument_type: instrument_type.clone(),
                    instrument_type_label,
                    instrument_symbol: Some(canonical_symbol.clone()),
                    instrument_exchange_mic: exchange_mic.clone(),
                    provider_config: provider_config.clone(),
                    provider_id: provider_id.clone(),
                    provider_symbol: provider_symbol.clone(),
                    notes: None,
                    metadata: None,
                })
            } else {
                None
            };

            // A new asset needs no exchange when the selected provider resolves it
            // from its own identifier, without a venue. A generic or fallback
            // resolution of a bare ticker doesn't qualify.
            let resolves_without_exchange = existing_asset_id.is_none()
                && quote_mode == QuoteMode::Market
                && exchange_mic.is_none()
                && provider_id
                    .as_deref()
                    .map(str::trim)
                    .zip(instrument_type.as_ref())
                    .and_then(|(provider, instrument_type)| {
                        Self::instrument_id_from_identity(
                            instrument_type,
                            &canonical_symbol,
                            None,
                            Some(&quote_ccy),
                        )
                        .and_then(|instrument| {
                            Self::rules_resolution(provider, instrument, Some(&quote_ccy))
                        })
                    })
                    .is_some_and(|resolved| resolved.source == ResolutionSource::Identifier);

            outputs.push(AssetResolutionOutput {
                key: input.key,
                source_symbol,
                canonical_symbol: Some(canonical_symbol),
                exchange_mic,
                quote_ccy: Some(quote_ccy),
                quote_ccy_source: Some(quote_ccy_source),
                instrument_type,
                kind: Some(kind),
                provider_id,
                provider_symbol,
                provider_config,
                review_symbol,
                existing_asset_id,
                name,
                draft,
                resolves_without_exchange,
            });
        }

        Ok(outputs)
    }

    /// Lists all assets with enriched fields (e.g., exchange_name)
    fn get_assets(&self) -> Result<Vec<Asset>> {
        let assets = self.asset_repository.list()?;
        Ok(assets.into_iter().map(|a| a.enrich()).collect())
    }

    /// Retrieves an asset by its ID with enriched fields
    fn get_asset_by_id(&self, asset_id: &str) -> Result<Asset> {
        self.asset_repository
            .get_by_id(asset_id)
            .map(|a| a.enrich())
    }

    fn get_asset_profile(&self, asset_id: &str) -> Result<AssetProfile> {
        let asset = self.get_asset_by_id(asset_id)?;
        let (valuation_market_price, valuation_market_currency) = self
            .quote_service
            .get_latest_quote(asset_id)
            .ok()
            .map(|quote| {
                let (amount, currency) = normalize_amount(quote.close, &quote.currency);
                (Some(amount), Some(currency.to_string()))
            })
            .unwrap_or((None, None));

        Ok(AssetProfile::new(
            asset,
            valuation_market_price,
            valuation_market_currency,
        ))
    }

    async fn delete_asset(&self, asset_id: &str) -> Result<()> {
        // Clean up sync state before deleting the asset to avoid orphaned records
        if let Err(e) = self.quote_service.delete_sync_state(asset_id).await {
            warn!("Failed to delete sync state for {}: {}", asset_id, e);
        }

        self.asset_repository.delete(asset_id).await
    }

    /// Updates an asset profile
    async fn update_asset_profile(
        &self,
        asset_id: &str,
        payload: UpdateAssetProfile,
    ) -> Result<Asset> {
        let existing_asset = self.asset_repository.get_by_id(asset_id)?;
        // An asset stays on its side: investments are held in accounts, and
        // alternative assets count toward net worth on their own.
        if payload
            .kind
            .as_ref()
            .is_some_and(|kind| kind.is_alternative() != existing_asset.kind.is_alternative())
        {
            return Err(Error::Validation(ValidationError::InvalidInput(
                "An asset can't move between investments and personal assets such as \
                 properties and vehicles. Create a new asset instead."
                    .to_string(),
            )));
        }
        let preview = self.normalize_profile_update(&existing_asset, payload)?;
        if preview.conflicting_asset.is_some() {
            return Err(Error::ConstraintViolation(format!(
                "{ASSET_IDENTITY_CONFLICT_PREFIX} An asset with this identity already exists. \
                 Your changes were not saved."
            )));
        }
        let payload = preview.profile;

        let asset = self
            .asset_repository
            .update_profile(asset_id, payload)
            .await?;

        if Self::should_reset_sync_state_after_profile_change(&existing_asset, &asset) {
            if let Err(err) = self
                .quote_service
                .reset_sync_state_for_profile_change(&asset.id)
                .await
            {
                warn!(
                    "Failed to reset quote sync state after asset profile update for {}: {}",
                    asset.id, err
                );
            }
        }

        self.event_sink
            .emit(DomainEvent::assets_updated(vec![asset.id.clone()]));

        Ok(asset)
    }

    fn preview_asset_profile_update(
        &self,
        asset_id: &str,
        payload: UpdateAssetProfile,
    ) -> Result<AssetProfileUpdatePreview> {
        let existing_asset = self.asset_repository.get_by_id(asset_id)?;
        self.normalize_profile_update(&existing_asset, payload)
    }

    async fn update_asset_metadata(
        &self,
        asset_id: &str,
        metadata: serde_json::Value,
    ) -> Result<Asset> {
        let asset = self
            .asset_repository
            .update_metadata(asset_id, metadata)
            .await?;

        self.event_sink
            .emit(DomainEvent::assets_updated(vec![asset.id.clone()]));

        Ok(asset)
    }

    /// Creates a new asset directly without network lookups.
    async fn create_asset(&self, mut new_asset: NewAsset) -> Result<Asset> {
        let canonical = canonicalize_market_identity(
            new_asset.instrument_type.clone(),
            new_asset
                .instrument_symbol
                .as_deref()
                .or(new_asset.display_code.as_deref()),
            new_asset.instrument_exchange_mic.as_deref(),
            Some(new_asset.quote_ccy.as_str()),
        );
        new_asset.display_code = canonical.display_code.or(new_asset.display_code.clone());
        new_asset.instrument_symbol = canonical
            .instrument_symbol
            .or(new_asset.instrument_symbol.clone());
        new_asset.instrument_exchange_mic = canonical
            .instrument_exchange_mic
            .or(new_asset.instrument_exchange_mic.clone());
        new_asset.quote_ccy = canonical
            .quote_ccy
            .or_else(|| {
                Self::expected_market_quote_ccy(
                    new_asset.instrument_type.as_ref(),
                    new_asset.quote_mode,
                    new_asset.instrument_exchange_mic.as_deref(),
                )
            })
            .unwrap_or(new_asset.quote_ccy);
        if new_asset.provider_config.is_none() {
            new_asset.provider_config = Self::provider_config_for_resolution(
                new_asset.provider_id.as_deref(),
                new_asset.provider_symbol.as_deref(),
                new_asset.instrument_type.as_ref(),
                new_asset.instrument_symbol.as_deref(),
                new_asset.instrument_exchange_mic.as_deref(),
                Some(new_asset.quote_ccy.as_str()),
            )
            .or_else(|| {
                Self::inferred_provider_config(
                    new_asset.quote_mode,
                    new_asset.instrument_type.as_ref(),
                    new_asset.instrument_symbol.as_deref(),
                    new_asset.instrument_exchange_mic.as_deref(),
                )
            });
        }

        // Pre-check: return existing asset if instrument_key already exists (avoids unique constraint error)
        let key_spec = AssetSpec {
            id: None,
            display_code: new_asset.display_code.clone(),
            instrument_symbol: new_asset.instrument_symbol.clone(),
            instrument_exchange_mic: new_asset.instrument_exchange_mic.clone(),
            instrument_type: new_asset.instrument_type.clone(),
            broker_instrument_subtype: None,
            quote_ccy: new_asset.quote_ccy.clone(),
            requested_quote_ccy: None,
            kind: new_asset.kind.clone(),
            quote_mode: Some(new_asset.quote_mode),
            name: new_asset.name.clone(),
            provider_config: None,
            provider_id: None,
            provider_symbol: None,
            metadata: None,
        };
        if let Some(key) = key_spec.instrument_key() {
            if let Ok(Some(existing)) = self.asset_repository.find_by_instrument_key(&key) {
                return Ok(existing);
            }
        }

        let instrument_type = new_asset.instrument_type.clone();
        // A label that contradicts the instrument type does not classify the asset.
        let instrument_type_label = new_asset.instrument_type_label.clone().filter(|label| {
            instrument_type
                .as_ref()
                .is_none_or(|it| InstrumentType::from_external_str(label).as_ref() == Some(it))
        });
        let name = new_asset.name.clone();
        let kind = new_asset.kind.clone();
        let asset = self.asset_repository.create(new_asset).await?;

        // Auto-classify the newly created asset
        self.classify_new_asset(
            &asset.id,
            instrument_type.as_ref(),
            instrument_type_label.as_deref(),
            name.as_deref(),
            &kind,
        )
        .await;

        // Emit event for newly created asset
        self.event_sink
            .emit(DomainEvent::assets_created(vec![asset.id.clone()]));

        Ok(asset)
    }

    fn find_asset_by_listing(
        &self,
        metadata: &super::assets_model::AssetMetadata,
        context_currency: Option<&str>,
    ) -> Option<Asset> {
        self.listing_match(metadata, context_currency)
    }

    fn listing_instrument_key(
        &self,
        metadata: &super::assets_model::AssetMetadata,
        context_currency: Option<&str>,
    ) -> Option<String> {
        Self::listing_key(metadata, context_currency)
    }

    /// Creates a minimal asset without network calls.
    /// Returns the existing asset if found, or creates a new minimal one.
    async fn get_or_create_minimal_asset(
        &self,
        asset_id: &str,
        context_currency: Option<String>,
        metadata: Option<super::assets_model::AssetMetadata>,
        quote_mode: Option<String>,
    ) -> Result<Asset> {
        let inferred_instrument_type = metadata.as_ref().and_then(|meta| {
            meta.instrument_symbol
                .as_ref()
                .filter(|s| !s.is_empty())
                .or(meta.display_code.as_ref().filter(|s| !s.is_empty()))
                .map(|_| {
                    meta.instrument_type
                        .clone()
                        .unwrap_or(InstrumentType::Equity)
                })
        });
        let requested_quote_mode = match quote_mode.as_deref() {
            Some("MANUAL") => Some(QuoteMode::Manual),
            Some("MARKET") => Some(QuoteMode::Market),
            _ => None,
        };

        // Try to get existing asset first
        match self.asset_repository.get_by_id(asset_id) {
            Ok(mut existing_asset) => {
                // Reactivate if previously deactivated (e.g., after account deletion)
                if !existing_asset.is_active {
                    info!("Reactivating previously deactivated asset: {}", asset_id);
                    self.asset_repository.reactivate(asset_id).await?;
                    existing_asset.is_active = true;
                }

                if inferred_instrument_type == Some(InstrumentType::Bond) {
                    if let Some(meta) = metadata.as_ref() {
                        if let Some(symbol) = meta
                            .instrument_symbol
                            .as_ref()
                            .or(meta.display_code.as_ref())
                        {
                            let mut spec = AssetSpec::market_instrument(
                                symbol.clone(),
                                symbol.clone(),
                                None,
                                InstrumentType::Bond,
                                existing_asset.quote_ccy.clone(),
                            );
                            spec.metadata = meta.asset_metadata.clone();
                            let resolutions = resolve_bond_aliases(
                                std::slice::from_ref(&spec),
                                &self.get_assets()?,
                            );
                            if let Some((matched_id, isin)) = resolutions[0].matched_isin() {
                                if matched_id == asset_id {
                                    return self.retain_bond_isin(asset_id, isin).await;
                                }
                            }
                        }
                    }
                }
                return Ok(existing_asset);
            }
            Err(Error::Database(DatabaseError::NotFound(_))) => {
                debug!(
                    "Asset not found locally, creating minimal asset: {}",
                    asset_id
                );
            }
            Err(e) => {
                error!("Error fetching asset by ID '{}': {}", asset_id, e);
                return Err(e);
            }
        }

        // Try to find existing asset by instrument_key before creating a new one
        if let Some(existing) = metadata
            .as_ref()
            .and_then(|meta| self.listing_match(meta, context_currency.as_deref()))
        {
            if !existing.is_active {
                self.asset_repository.reactivate(&existing.id).await?;
            }
            return Ok(existing);
        }

        // Use metadata kind if provided, otherwise default to Investment
        let kind = metadata
            .as_ref()
            .and_then(|m| m.kind.clone())
            .unwrap_or(AssetKind::Investment);

        // Determine quote mode: use input if provided, otherwise default based on kind
        let quote_mode =
            requested_quote_mode.unwrap_or_else(|| Self::default_quote_mode_for_kind(&kind));

        // Extract exchange_mic from metadata
        let exchange_mic = metadata
            .as_ref()
            .and_then(|m| m.instrument_exchange_mic.clone());

        let instrument_type = inferred_instrument_type;
        let allow_provider_lookup = quote_mode == QuoteMode::Market
            && !matches!(
                instrument_type.as_ref(),
                Some(InstrumentType::Crypto | InstrumentType::Fx)
            );
        let symbol_for_resolution = metadata
            .as_ref()
            .and_then(|m| m.instrument_symbol.as_deref().or(m.display_code.as_deref()));
        let explicit_requested_quote_ccy = metadata
            .as_ref()
            .and_then(|m| m.requested_quote_ccy.as_deref());
        let (currency, _) = self
            .resolve_quote_ccy(
                symbol_for_resolution,
                exchange_mic.as_deref(),
                instrument_type.as_ref(),
                explicit_requested_quote_ccy,
                None,
                context_currency
                    .as_deref()
                    .filter(|c| !c.trim().is_empty())
                    .or(Some("USD")),
                allow_provider_lookup,
            )
            .await;

        let name = metadata.as_ref().and_then(|m| m.name.clone());
        let asset_metadata_json = metadata.as_ref().and_then(|m| m.asset_metadata.clone());
        let explicit_provider_config = metadata.as_ref().and_then(|m| m.provider_config.clone());
        let provider_id = metadata.as_ref().and_then(|m| m.provider_id.clone());
        let provider_symbol = metadata.as_ref().and_then(|m| m.provider_symbol.clone());
        let canonical_identity = canonicalize_market_identity(
            instrument_type.clone(),
            metadata
                .as_ref()
                .and_then(|m| m.instrument_symbol.as_deref().or(m.display_code.as_deref())),
            exchange_mic.as_deref(),
            Some(currency.as_str()),
        );
        let provider_config = explicit_provider_config.or_else(|| match quote_mode {
            QuoteMode::Market => Self::provider_config_for_resolution(
                provider_id.as_deref(),
                provider_symbol.as_deref(),
                instrument_type.as_ref(),
                canonical_identity.instrument_symbol.as_deref(),
                canonical_identity
                    .instrument_exchange_mic
                    .as_deref()
                    .or(exchange_mic.as_deref()),
                Some(currency.as_str()),
            )
            .or_else(|| {
                Self::inferred_provider_config(
                    quote_mode,
                    instrument_type.as_ref(),
                    canonical_identity.instrument_symbol.as_deref(),
                    canonical_identity
                        .instrument_exchange_mic
                        .as_deref()
                        .or(exchange_mic.as_deref()),
                )
            }),
            QuoteMode::Manual => None,
        });

        let new_asset = NewAsset {
            id: Some(asset_id.to_string()),
            kind,
            name,
            quote_mode,
            quote_ccy: canonical_identity.quote_ccy.unwrap_or(currency),
            instrument_exchange_mic: canonical_identity.instrument_exchange_mic.or(exchange_mic),
            instrument_symbol: canonical_identity.instrument_symbol,
            instrument_type,
            display_code: canonical_identity
                .display_code
                .or_else(|| metadata.as_ref().and_then(|m| m.display_code.clone())),
            provider_config,
            provider_id,
            provider_symbol,
            metadata: asset_metadata_json,
            is_active: true,
            ..Default::default()
        };

        debug!(
            "Creating minimal asset: id={}, kind={:?}, quote_mode={:?}, name={:?}",
            asset_id, new_asset.kind, new_asset.quote_mode, new_asset.name
        );

        let instrument_type = new_asset.instrument_type.clone();
        let name = new_asset.name.clone();
        let kind = new_asset.kind.clone();
        let asset = self.asset_repository.create(new_asset).await?;

        // Auto-classify the newly created asset
        self.classify_new_asset(
            &asset.id,
            instrument_type.as_ref(),
            metadata
                .as_ref()
                .and_then(|m| m.instrument_type_label.as_deref()),
            name.as_deref(),
            &kind,
        )
        .await;

        // Emit event for newly created asset
        self.event_sink
            .emit(DomainEvent::assets_created(vec![asset.id.clone()]));

        Ok(asset)
    }

    /// Updates the quote mode for an asset (MARKET, MANUAL)
    async fn update_quote_mode(&self, asset_id: &str, quote_mode: &str) -> Result<Asset> {
        let asset = self.update_quote_mode_silent(asset_id, quote_mode).await?;
        self.event_sink
            .emit(DomainEvent::assets_updated(vec![asset.id.clone()]));
        Ok(asset)
    }

    /// Updates quote mode without emitting domain events.
    /// Switching to Manual means providers will no longer sync this asset,
    /// so clear any stale error state to keep the health panel clean.
    async fn update_quote_mode_silent(&self, asset_id: &str, quote_mode: &str) -> Result<Asset> {
        let asset = self
            .asset_repository
            .update_quote_mode(asset_id, quote_mode)
            .await?;

        if asset.quote_mode == QuoteMode::Manual {
            if let Err(e) = self.quote_service.delete_sync_state(asset_id).await {
                warn!("Failed to clear sync state for {}: {:?}", asset_id, e);
            }
        }

        Ok(asset)
    }

    async fn get_assets_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
        self.asset_repository.list_by_asset_ids(asset_ids)
    }

    /// Enriches an existing asset's profile with data from market data provider.
    /// Updates the profile JSON (sectors, countries, website) and notes fields.
    async fn enrich_asset_profile(&self, asset_id: &str) -> Result<Asset> {
        let outcome = self.enrich_asset_profile_silent(asset_id).await?;
        if outcome.multiplier_changed {
            self.event_sink
                .emit(DomainEvent::assets_updated(vec![outcome.asset.id.clone()]));
        }
        Ok(outcome.asset)
    }

    /// Enriches multiple assets in batch, with deduplication and sync state tracking.
    async fn enrich_assets(&self, asset_ids: Vec<String>) -> Result<(usize, usize, usize)> {
        if asset_ids.is_empty() {
            return Ok((0, 0, 0));
        }

        // Deduplicate
        let unique_ids: Vec<String> = asset_ids
            .into_iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        if unique_ids.is_empty() {
            debug!("No enrichable assets in batch");
            return Ok((0, 0, 0));
        }

        let unique_ids_len = unique_ids.len();

        // Filter to only assets that need enrichment
        let ids_to_enrich: Vec<String> = unique_ids
            .into_iter()
            .filter(|asset_id| {
                let needs = match self.quote_service.get_sync_state(asset_id) {
                    Ok(Some(state)) => state.needs_profile_enrichment(),
                    Ok(None) => true,
                    Err(_) => true,
                };
                if !needs {
                    debug!("Skipping enrichment for {} - already enriched", asset_id);
                }
                needs
            })
            .collect();

        let skipped_count = unique_ids_len - ids_to_enrich.len();

        // Enrich assets concurrently (up to 5 at a time)
        let results: Vec<(String, Result<AssetEnrichmentOutcome>)> = stream::iter(ids_to_enrich)
            .map(|asset_id| async move {
                let result = self.enrich_asset_profile_silent(&asset_id).await;
                if result.is_ok() {
                    if let Err(e) = self.quote_service.mark_profile_enriched(&asset_id).await {
                        warn!("Failed to mark profile enriched for {}: {}", asset_id, e);
                    }
                }
                (asset_id, result)
            })
            .buffer_unordered(5)
            .collect()
            .await;

        let mut enriched_count = 0;
        let mut failed_count = 0;
        let mut multiplier_changed_asset_ids = Vec::new();
        for (asset_id, result) in &results {
            match result {
                Ok(outcome) => {
                    enriched_count += 1;
                    if outcome.multiplier_changed {
                        multiplier_changed_asset_ids.push(outcome.asset.id.clone());
                    }
                    info!("Successfully enriched asset profile: {}", asset_id);
                }
                Err(e) => {
                    debug!("Failed to enrich asset {}: {}", asset_id, e);
                    failed_count += 1;
                }
            }
        }

        if !multiplier_changed_asset_ids.is_empty() {
            multiplier_changed_asset_ids.sort();
            multiplier_changed_asset_ids.dedup();
            self.event_sink
                .emit(DomainEvent::assets_updated(multiplier_changed_asset_ids));
        }

        Ok((enriched_count, skipped_count, failed_count))
    }

    async fn cleanup_legacy_metadata(&self, asset_id: &str) -> Result<()> {
        self.asset_repository
            .cleanup_legacy_metadata(asset_id)
            .await
    }

    async fn merge_unknown_asset(
        &self,
        resolved_asset_id: &str,
        unknown_asset_id: &str,
        activity_repository: &dyn crate::activities::ActivityRepositoryTrait,
    ) -> Result<u32> {
        info!(
            "Merging UNKNOWN asset {} into resolved asset {}",
            unknown_asset_id, resolved_asset_id
        );

        let (account_ids, currencies) = match activity_repository
            .get_activity_accounts_and_currencies_by_asset_id(unknown_asset_id)
            .await
        {
            Ok(data) => data,
            Err(e) => {
                warn!(
                    "Failed to load account_ids/currencies for UNKNOWN asset {}: {}",
                    unknown_asset_id, e
                );
                (Vec::new(), Vec::new())
            }
        };

        // 1. Copy user metadata (notes) from UNKNOWN to resolved
        if let Err(e) = self
            .asset_repository
            .copy_user_metadata(unknown_asset_id, resolved_asset_id)
            .await
        {
            warn!(
                "Failed to copy user metadata from {} to {}: {}",
                unknown_asset_id, resolved_asset_id, e
            );
        }

        // 2. Reassign all activities from UNKNOWN to resolved
        let activities_migrated = activity_repository
            .reassign_asset(unknown_asset_id, resolved_asset_id)
            .await?;

        // 3. Deactivate the UNKNOWN asset
        if let Err(e) = self.asset_repository.deactivate(unknown_asset_id).await {
            warn!(
                "Failed to deactivate UNKNOWN asset {}: {}",
                unknown_asset_id, e
            );
        }

        // 4. Emit assets_merged domain event
        self.event_sink.emit(DomainEvent::assets_merged(
            unknown_asset_id.to_string(),
            resolved_asset_id.to_string(),
            activities_migrated,
        ));

        // 5. Emit activities_changed to trigger recalculation for affected accounts
        if activities_migrated > 0 {
            let asset_ids = vec![unknown_asset_id.to_string(), resolved_asset_id.to_string()];
            self.event_sink.emit(DomainEvent::activities_changed(
                account_ids,
                asset_ids,
                currencies,
                None,
            ));
        }

        info!(
            "Merged UNKNOWN asset {} into {}: {} activities migrated",
            unknown_asset_id, resolved_asset_id, activities_migrated
        );

        Ok(activities_migrated)
    }

    fn preview_split_asset_merge(
        &self,
        survivor_id: &str,
        duplicate_id: &str,
    ) -> Result<AssetMergePreview> {
        self.asset_repository
            .preview_merge(survivor_id, duplicate_id)
    }

    async fn merge_split_asset(
        &self,
        survivor_id: &str,
        duplicate_id: &str,
    ) -> Result<AssetMergeReport> {
        info!(
            "Merging split asset {} into canonical asset {}",
            duplicate_id, survivor_id
        );
        let report = self
            .asset_repository
            .merge_into(survivor_id, duplicate_id)
            .await?;

        // A full rebuild (no earliest date) of every account that referenced
        // either row. AssetsUpdated would rebuild every account instead.
        if !report.affected_account_ids.is_empty() {
            self.event_sink.emit(DomainEvent::activities_changed(
                report.affected_account_ids.clone(),
                vec![survivor_id.to_string(), duplicate_id.to_string()],
                report.currencies.clone(),
                None,
            ));
        } else if report.quotes_moved > 0 {
            // No account references either row, but a holdings snapshot of the
            // survivor reads the moved prices. The quote triggers marked its
            // holders; this runs the job that revalues them.
            self.event_sink.emit(DomainEvent::PriceHistoryChanged);
        }
        if !report.changed_taxonomy_ids.is_empty() {
            self.event_sink
                .emit(DomainEvent::asset_classifications_changed(
                    vec![survivor_id.to_string()],
                    report.changed_taxonomy_ids.clone(),
                ));
        }
        self.event_sink.emit(DomainEvent::assets_merged(
            duplicate_id.to_string(),
            survivor_id.to_string(),
            report.activities_moved,
        ));

        Ok(report)
    }

    async fn ensure_assets(
        &self,
        mut specs: Vec<AssetSpec>,
        _activity_repository: &dyn crate::activities::ActivityRepositoryTrait,
    ) -> Result<EnsureAssetsResult> {
        if specs.is_empty() {
            return Ok(EnsureAssetsResult::default());
        }

        let input_keys: Vec<Option<String>> = specs
            .iter()
            .map(|spec| spec.id.clone().or_else(|| spec.instrument_key()))
            .collect();
        let bond_resolutions = if specs
            .iter()
            .any(|spec| spec.instrument_type == Some(InstrumentType::Bond))
        {
            resolve_bond_aliases(&specs, &self.get_assets()?)
        } else {
            vec![BondAliasResolution::default(); specs.len()]
        };
        let matched_bond_isins: HashMap<_, _> = bond_resolutions
            .iter()
            .filter_map(BondAliasResolution::matched_isin)
            .map(|(id, isin)| (id.to_string(), isin.to_string()))
            .collect();
        for (spec, resolution) in specs.iter_mut().zip(&bond_resolutions) {
            resolution.apply_to_spec(spec);
        }
        let input_to_resolved_key: Vec<(Option<String>, Option<String>)> = input_keys
            .into_iter()
            .zip(&specs)
            .map(|(input, spec)| (input, spec.id.clone().or_else(|| spec.instrument_key())))
            .collect();

        // Deduplicate specs by ID (if present) or by instrument_key
        let unique_specs: Vec<AssetSpec> = specs
            .into_iter()
            .zip(&input_to_resolved_key)
            .fold(HashMap::new(), |mut map, (spec, (input_key, _))| {
                let key = spec.id.clone().unwrap_or_else(|| {
                    spec.instrument_key().unwrap_or_else(|| {
                        format!(
                            "{}:{}@{}",
                            spec.instrument_type
                                .as_ref()
                                .map(|t| t.as_db_str())
                                .unwrap_or("?"),
                            spec.instrument_symbol.as_deref().unwrap_or(""),
                            spec.instrument_exchange_mic.as_deref().unwrap_or("")
                        )
                    })
                });
                let is_original_identity = spec.instrument_key().as_ref() == input_key.as_ref();
                match map.entry(key) {
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert((spec, is_original_identity));
                    }
                    std::collections::hash_map::Entry::Occupied(mut entry)
                        if is_original_identity && !entry.get().1 =>
                    {
                        entry.insert((spec, true));
                    }
                    _ => {}
                }
                map
            })
            .into_values()
            .map(|(spec, _)| spec)
            .collect();

        // Pre-resolve specs without IDs by looking up via instrument_key
        let mut resolved_specs: Vec<AssetSpec> = Vec::with_capacity(unique_specs.len());
        for mut spec in unique_specs {
            if spec.id.is_none() {
                if let Some(key) = spec.instrument_key() {
                    if let Ok(Some(existing)) = self.asset_repository.find_by_instrument_key(&key) {
                        spec.id = Some(existing.id);
                    }
                }
            }
            resolved_specs.push(spec);
        }

        // Collect IDs of specs that have them (for existing asset lookup)
        let ids: Vec<String> = resolved_specs.iter().filter_map(|s| s.id.clone()).collect();

        // 1. Pre-read existing assets by requested IDs.
        let existing_ids: HashSet<String> = if !ids.is_empty() {
            self.asset_repository
                .list_by_asset_ids(&ids)?
                .into_iter()
                .map(|a| a.id)
                .collect()
        } else {
            HashSet::new()
        };

        // 2. Batch upsert all specs (INSERT OR IGNORE)
        // Resolve quote currencies with deduped input keys and bounded parallelism.
        const QUOTE_RESOLUTION_CONCURRENCY: usize = 8;
        let build_resolution_key =
            |symbol: Option<&str>,
             exchange_mic: Option<&str>,
             instrument_type: Option<&InstrumentType>,
             explicit_quote_ccy: Option<&str>,
             terminal_fallback: &str,
             allow_provider_lookup: bool| {
                let lookup_flag = if allow_provider_lookup { "1" } else { "0" };
                format!(
                    "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
                    symbol.unwrap_or_default(),
                    exchange_mic.unwrap_or_default(),
                    instrument_type.map(|it| it.as_db_str()).unwrap_or_default(),
                    explicit_quote_ccy.unwrap_or_default(),
                    terminal_fallback,
                    lookup_flag
                )
            };

        type CreateResolutionInput = (
            Option<String>,
            Option<String>,
            Option<InstrumentType>,
            Option<String>,
            String,
            bool,
        );
        let mut specs_for_create: Vec<(AssetSpec, Option<String>)> =
            Vec::with_capacity(resolved_specs.len());
        let mut resolution_inputs_by_key: HashMap<String, CreateResolutionInput> = HashMap::new();

        for spec in &resolved_specs {
            let resolved_spec = spec.clone();
            // A stored asset keeps its currency and is not created again, so
            // there is nothing to resolve, or to ask a provider about.
            if resolved_spec
                .id
                .as_ref()
                .is_some_and(|id| existing_ids.contains(id))
            {
                specs_for_create.push((resolved_spec, None));
                continue;
            }
            let quote_mode = resolved_spec
                .quote_mode
                .unwrap_or_else(|| Self::default_quote_mode_for_kind(&resolved_spec.kind));
            let allow_provider_lookup = quote_mode == QuoteMode::Market
                && !matches!(
                    resolved_spec.instrument_type.as_ref(),
                    Some(InstrumentType::Crypto | InstrumentType::Fx)
                );
            let symbol = resolved_spec
                .instrument_symbol
                .as_deref()
                .or(resolved_spec.display_code.as_deref());
            let exchange_mic = resolved_spec.instrument_exchange_mic.as_deref();
            let instrument_type = resolved_spec.instrument_type.as_ref();
            let explicit_quote_ccy = resolved_spec.requested_quote_ccy.as_deref();
            let terminal_fallback = resolved_spec.quote_ccy.as_str();
            let resolution_key = build_resolution_key(
                symbol,
                exchange_mic,
                instrument_type,
                explicit_quote_ccy,
                terminal_fallback,
                allow_provider_lookup,
            );

            resolution_inputs_by_key
                .entry(resolution_key.clone())
                .or_insert((
                    symbol.map(|s| s.to_string()),
                    exchange_mic.map(|mic| mic.to_string()),
                    instrument_type.cloned(),
                    explicit_quote_ccy.map(|quote_ccy| quote_ccy.to_string()),
                    terminal_fallback.to_string(),
                    allow_provider_lookup,
                ));
            specs_for_create.push((resolved_spec, Some(resolution_key)));
        }

        let resolved_quote_ccy_by_key: HashMap<String, String> =
            stream::iter(resolution_inputs_by_key)
                .map(|(resolution_key, input)| async move {
                    let (
                        symbol,
                        exchange_mic,
                        instrument_type,
                        explicit_quote_ccy,
                        terminal_fallback,
                        allow_provider_lookup,
                    ) = input;
                    let (resolved_quote_ccy, _) = self
                        .resolve_quote_ccy(
                            symbol.as_deref(),
                            exchange_mic.as_deref(),
                            instrument_type.as_ref(),
                            explicit_quote_ccy.as_deref(),
                            None,
                            Some(terminal_fallback.as_str()),
                            allow_provider_lookup,
                        )
                        .await;
                    (resolution_key, resolved_quote_ccy)
                })
                .buffer_unordered(QUOTE_RESOLUTION_CONCURRENCY)
                .collect::<Vec<(String, String)>>()
                .await
                .into_iter()
                .collect();

        for (spec, resolution_key) in &mut specs_for_create {
            if let Some(resolved_quote_ccy) = resolution_key
                .as_ref()
                .and_then(|key| resolved_quote_ccy_by_key.get(key))
            {
                spec.quote_ccy = resolved_quote_ccy.clone();
            }
        }

        let new_assets: Vec<NewAsset> = specs_for_create
            .iter()
            .filter(|(spec, _)| {
                spec.id
                    .as_ref()
                    .map(|id| !existing_ids.contains(id))
                    .unwrap_or(true)
            })
            .map(|(spec, _)| self.new_asset_from_spec(spec))
            .collect();

        let created_ids: Vec<String> = self
            .asset_repository
            .create_batch(new_assets)
            .await?
            .into_iter()
            .map(|asset| asset.id)
            .collect();

        // Reactivate any pre-existing assets that were deactivated
        for asset in self.asset_repository.list_by_asset_ids(&ids)? {
            if !asset.is_active && existing_ids.contains(&asset.id) {
                info!("Reactivating previously deactivated asset: {}", asset.id);
                self.asset_repository.reactivate(&asset.id).await?;
            }
        }

        // 3. Fetch all requested assets (by ID + by instrument_key for specs without IDs)
        let mut assets_map: HashMap<String, Asset> = if !ids.is_empty() {
            self.asset_repository
                .list_by_asset_ids(&ids)?
                .into_iter()
                .map(|a| (a.id.clone(), a))
                .collect()
        } else {
            HashMap::new()
        };

        // Also look up assets for specs that didn't have IDs (created with DB-generated UUIDs)
        for spec in &resolved_specs {
            if spec.id.is_none() {
                if let Some(key) = spec.instrument_key() {
                    if let Ok(Some(asset)) = self.asset_repository.find_by_instrument_key(&key) {
                        assets_map.insert(asset.id.clone(), asset);
                    }
                }
            }
        }

        // 4. Auto-classify newly created assets (instrument_type + asset_class)
        if let Some(taxonomy_service) = &self.taxonomy_service {
            let classifier = AutoClassificationService::new(Arc::clone(taxonomy_service));
            let created_set: HashSet<&str> = created_ids.iter().map(|id| id.as_str()).collect();
            for (spec, _) in &specs_for_create {
                let asset_id = spec.id.as_deref().or_else(|| {
                    spec.instrument_key().and_then(|key| {
                        assets_map
                            .values()
                            .find(|a| a.instrument_key.as_deref() == Some(key.as_str()))
                            .map(|a| a.id.as_str())
                    })
                });
                if let Some(id) = asset_id {
                    if created_set.contains(id) {
                        if let Some(subtype) = spec.broker_instrument_subtype.filter(|_| {
                            spec.instrument_type == Some(InstrumentType::Equity)
                                && spec.kind == AssetKind::Investment
                        }) {
                            classifier.classify_new_broker_instrument(id, subtype).await;
                        } else {
                            classifier
                                .classify_from_spec(id, spec.instrument_type.as_ref(), &spec.kind)
                                .await;
                        }
                    }
                }
            }
        }

        for (asset_id, isin) in matched_bond_isins {
            let asset = self.retain_bond_isin(&asset_id, &isin).await?;
            assets_map.insert(asset_id, asset);
        }

        // 5. Emit batch event for created assets
        if !created_ids.is_empty() {
            self.event_sink
                .emit(DomainEvent::assets_created(created_ids.clone()));
        }
        let key_to_id: HashMap<String, String> = assets_map
            .values()
            .filter_map(|asset| Some((asset.instrument_key.clone()?, asset.id.clone())))
            .chain(assets_map.keys().map(|id| (id.clone(), id.clone())))
            .collect();
        let input_to_asset_id = input_to_resolved_key
            .into_iter()
            .filter_map(|(input, resolved)| Some((input?, key_to_id.get(&resolved?)?.clone())))
            .collect();

        Ok(EnsureAssetsResult {
            assets: assets_map,
            input_to_asset_id,
            created_ids,
            merge_candidates: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::assets_model::{
        Asset, AssetKind, AssetSpec, InstrumentType, NewAsset, ProviderProfile,
        QuoteCcyResolutionSource, UpdateAssetProfile,
    };
    use super::{
        merge_bond_profile, AssetRepositoryTrait, AssetService, AssetServiceTrait, QuoteMode,
    };
    use crate::assets::AssetResolutionInput;
    use crate::errors::{DatabaseError, Error, Result};
    use crate::events::{DomainEvent, MockDomainEventSink};
    use crate::quotes::{
        LatestQuotePair, LatestQuoteSnapshot, ProviderInfo, Quote, QuoteImport, QuoteServiceTrait,
        QuoteSyncState, SymbolSearchResult, SymbolSyncPlan, SyncMode, SyncResult,
    };
    use chrono::{NaiveDate, Utc};
    use rust_decimal::Decimal;
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn bond_import_reuses_legacy_metadata_without_changing_currency() {
        let mut stored = treasury_test_asset();
        stored.instrument_symbol = Some("BROKER-ID".into());
        stored.instrument_key = Some("BOND:BROKER-ID".into());
        stored.quote_ccy = "CAD".into();
        stored.metadata = Some(serde_json::json!({"bond": {"isin": "US912810TH14"}}));
        let service = test_asset_service(vec![stored], TestQuoteService::default());
        let mut input = import_input("912810TH1", "USD");
        input.instrument_type = Some(InstrumentType::Bond);
        let result = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap();
        assert_eq!(result[0].existing_asset_id.as_deref(), Some("treasury"));
        assert_eq!(result[0].quote_ccy.as_deref(), Some("CAD"));
    }

    #[tokio::test]
    async fn bond_import_rejects_competing_batch_isins() {
        let cusip = "135087D27";
        let stored = Asset {
            id: "stored".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some(cusip.into()),
            instrument_key: Some(format!("BOND:{cusip}")),
            ..Default::default()
        };
        let service = test_asset_service(vec![stored], TestQuoteService::default());
        let inputs = ["CA", "US"].map(|country| {
            let mut input =
                import_input(&crate::utils::cusip::cusip_to_isin(cusip, country), "USD");
            input.instrument_type = Some(InstrumentType::Bond);
            input
        });
        let result = service
            .resolve_import_asset_inputs(inputs.into())
            .await
            .unwrap();
        assert!(result
            .iter()
            .all(|output| output.existing_asset_id.is_none()));
    }

    #[tokio::test]
    async fn bond_import_reuses_mic_qualified_broker_symbol() {
        let unqualified = Asset {
            id: "unqualified-bond".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("ABC".into()),
            instrument_key: Some("BOND:ABC".into()),
            quote_ccy: "USD".into(),
            ..Default::default()
        };
        let stored = Asset {
            id: "broker-bond".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("ABC".into()),
            instrument_exchange_mic: Some("XTSE".into()),
            instrument_key: Some("BOND:ABC@XTSE".into()),
            quote_ccy: "CAD".into(),
            ..Default::default()
        };
        let service = test_asset_service(vec![unqualified, stored], TestQuoteService::default());
        let mut input = import_input("ABC", "CAD");
        input.instrument_type = Some(InstrumentType::Bond);
        input.exchange_mic = Some("XTSE".into());
        let result = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap();
        assert_eq!(result[0].existing_asset_id.as_deref(), Some("broker-bond"));
        assert_eq!(result[0].exchange_mic.as_deref(), Some("XTSE"));
        assert_eq!(result[0].quote_ccy.as_deref(), Some("CAD"));
    }

    #[tokio::test]
    async fn existing_cusip_asset_retains_incoming_isin_for_quotes() {
        let asset = Asset {
            id: "apple-bond".into(),
            is_active: true,
            instrument_symbol: Some("037833EZ9".into()),
            instrument_key: Some("BOND:037833EZ9".into()),
            instrument_type: Some(InstrumentType::Bond),
            quote_ccy: "USD".into(),
            metadata: Some(
                serde_json::json!({"custom": true, "identifiers": {"isin": "INVALID"}, "bond": {"couponRate": 0.05}}),
            ),
            ..Default::default()
        };
        let service = test_asset_service(vec![asset], TestQuoteService::default());
        let mut input = import_input("US037833EZ91", "USD");
        input.instrument_type = Some(InstrumentType::Bond);
        let preview = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap();
        assert_eq!(preview[0].existing_asset_id.as_deref(), Some("apple-bond"));
        assert_eq!(preview[0].canonical_symbol.as_deref(), Some("US037833EZ91"));
        assert_eq!(
            service
                .get_asset_by_id("apple-bond")
                .unwrap()
                .metadata
                .unwrap()["identifiers"]["isin"],
            "INVALID"
        );
        let metadata = super::super::AssetMetadata {
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("US037833EZ91".into()),
            ..Default::default()
        };
        for _ in 0..2 {
            let asset = service
                .get_or_create_minimal_asset(
                    "apple-bond",
                    Some("USD".into()),
                    Some(metadata.clone()),
                    None,
                )
                .await
                .unwrap();
            assert_eq!(asset.id, "apple-bond");
            assert_eq!(asset.instrument_symbol.as_deref(), Some("037833EZ9"));
            assert_eq!(
                asset.metadata.as_ref().unwrap()["identifiers"]["isin"],
                "US037833EZ91"
            );
            assert_eq!(asset.metadata.as_ref().unwrap()["custom"], true);
            assert_eq!(
                asset.bond_spec().unwrap().coupon_rate,
                Some(Decimal::new(5, 2))
            );
            assert!(
                matches!(asset.to_instrument_id(), Some(super::super::InstrumentId::Bond { isin }) if isin.as_ref() == "US037833EZ91")
            );
        }
    }

    /// #396: SILV.L trades in USD even if the account buying it is in EUR.
    #[tokio::test]
    async fn issue_396_london_listing_keeps_provider_currency_in_a_euro_account() {
        let quotes = TestQuoteService {
            resolved_currency: Some("USD".into()),
            ..Default::default()
        };
        let service = test_asset_service(Vec::new(), quotes);
        let listing = super::super::AssetMetadata {
            instrument_symbol: Some("SILV".into()),
            instrument_exchange_mic: Some("XLON".into()),
            instrument_type: Some(InstrumentType::Equity),
            ..Default::default()
        };
        let asset = service
            .get_or_create_minimal_asset("silv", Some("EUR".into()), Some(listing), None)
            .await
            .unwrap();
        assert_eq!(asset.quote_ccy, "USD");
        assert_eq!(
            service
                .asset_repository
                .get_by_id(&asset.id)
                .unwrap()
                .quote_ccy,
            "USD"
        );
    }

    #[tokio::test]
    async fn find_asset_by_listing_matches_what_saving_a_listing_reuses() {
        let service = test_asset_service(Vec::new(), TestQuoteService::default());
        let listing = super::super::AssetMetadata {
            instrument_symbol: Some("AAPL".into()),
            display_code: Some("AAPL".into()),
            instrument_exchange_mic: Some("XNAS".into()),
            instrument_type: Some(InstrumentType::Equity),
            requested_quote_ccy: Some("USD".into()),
            ..Default::default()
        };
        assert!(service
            .find_asset_by_listing(&listing, Some("USD"))
            .is_none());

        let created = service
            .get_or_create_minimal_asset("first", Some("USD".into()), Some(listing.clone()), None)
            .await
            .unwrap();
        let found = service
            .find_asset_by_listing(&listing, Some("USD"))
            .expect("the created asset is found");
        assert_eq!(found.id, created.id);
        // Saving the same listing again under a new id reuses that asset.
        let reused = service
            .get_or_create_minimal_asset("second", Some("USD".into()), Some(listing.clone()), None)
            .await
            .unwrap();
        assert_eq!(reused.id, created.id);

        let other = super::super::AssetMetadata {
            instrument_symbol: Some("MSFT".into()),
            display_code: Some("MSFT".into()),
            ..listing
        };
        assert!(service.find_asset_by_listing(&other, Some("USD")).is_none());
    }

    fn treasury_test_asset() -> Asset {
        Asset {
            id: "treasury".into(),
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("US912810TH14".into()),
            instrument_key: Some("BOND:US912810TH14".into()),
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".into(),
            metadata: Some(serde_json::json!({"custom": true, "bond": {"couponRate": 0.04}})),
            ..Default::default()
        }
    }

    fn bond_profile() -> ProviderProfile {
        ProviderProfile {
            bond: Some(super::super::BondSpec {
                isin: Some("US912810TH14".into()),
                treasury_type: Some("Bond".into()),
                coupon_rate: Some(Decimal::new(5, 2)),
                maturity_date: Some(NaiveDate::from_ymd_opt(2043, 5, 15).unwrap()),
                coupon_frequency: Some("SEMI_ANNUAL".into()),
                face_value: Some(Decimal::from(1000)),
            }),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn ensure_bond_broker_symbols_preserve_venues() {
        use crate::activities::activities_service_tests::tests::MockActivityRepository;
        for existing in [false, true] {
            let mut assets = vec![Asset {
                id: "unqualified-bond".into(),
                is_active: true,
                instrument_type: Some(InstrumentType::Bond),
                instrument_symbol: Some("ABC".into()),
                instrument_key: Some("BOND:ABC".into()),
                quote_ccy: "USD".into(),
                ..Default::default()
            }];
            let venues = [("XTSE", "CAD"), ("XNYS", "USD")];
            if existing {
                for (mic, currency) in venues {
                    assets.push(Asset {
                        id: format!("bond-{mic}"),
                        is_active: true,
                        instrument_type: Some(InstrumentType::Bond),
                        instrument_symbol: Some("ABC".into()),
                        instrument_exchange_mic: Some(mic.into()),
                        instrument_key: Some(format!("BOND:ABC@{mic}")),
                        quote_ccy: currency.into(),
                        ..Default::default()
                    });
                }
            }
            let quotes = Arc::new(TestQuoteService {
                reject_provider_calls: true,
                ..Default::default()
            });
            let service = AssetService::new(
                Arc::new(TestAssetRepository::with_assets(assets)),
                quotes.clone(),
            )
            .unwrap();
            let specs = venues
                .into_iter()
                .map(|(mic, currency)| {
                    AssetSpec::market_instrument(
                        "ABC".into(),
                        "ABC".into(),
                        Some(mic.into()),
                        InstrumentType::Bond,
                        currency.into(),
                    )
                })
                .collect();
            let result = service
                .ensure_assets(specs, &MockActivityRepository::default())
                .await
                .unwrap();

            assert_eq!(result.assets.len(), 2);
            assert_eq!(result.created_ids.len(), if existing { 0 } else { 2 });
            assert_eq!(service.get_assets().unwrap().len(), 3);
            for (mic, currency) in venues {
                let key = format!("BOND:ABC@{mic}");
                let id = result.input_to_asset_id.get(&key).unwrap();
                let asset = &result.assets[id];
                assert_ne!(id, "unqualified-bond");
                if existing {
                    assert_eq!(id, &format!("bond-{mic}"));
                }
                assert_eq!(asset.instrument_key.as_deref(), Some(key.as_str()));
                assert_eq!(asset.instrument_exchange_mic.as_deref(), Some(mic));
                assert_eq!(asset.quote_ccy, currency);
            }
            assert!(quotes.search_calls.lock().unwrap().is_empty());
            assert!(quotes.profile_calls.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn ensure_bonds_uses_local_resolution_and_creation_events() {
        use crate::activities::activities_service_tests::tests::MockActivityRepository;
        for existing in [false, true] {
            let mut asset = treasury_test_asset();
            asset.is_active = true;
            let repo = Arc::new(TestAssetRepository::with_assets(if existing {
                vec![asset]
            } else {
                vec![]
            }));
            let quotes = Arc::new(TestQuoteService {
                reject_provider_calls: true,
                ..Default::default()
            });
            let events = Arc::new(MockDomainEventSink::new());
            let service = AssetService::new(repo, quotes.clone())
                .unwrap()
                .with_event_sink(events.clone());
            let spec = AssetSpec::market_instrument(
                "US912810TH14".into(),
                "US912810TH14".into(),
                None,
                InstrumentType::Bond,
                "USD".into(),
            );
            let result = service
                .ensure_assets(vec![spec], &MockActivityRepository::default())
                .await
                .unwrap();
            assert_eq!(result.assets.len(), 1);
            assert_eq!(result.input_to_asset_id.len(), 1);
            assert!(quotes.profile_calls.lock().unwrap().is_empty());
            let emitted = events.events();
            if existing {
                assert!(result.created_ids.is_empty());
                assert!(emitted
                    .iter()
                    .all(|event| matches!(event, DomainEvent::AssetsUpdated { .. })));
            } else {
                assert_eq!(result.created_ids.len(), 1);
                assert!(
                    matches!(&emitted[..], [DomainEvent::AssetsCreated { asset_ids }] if asset_ids == &result.created_ids)
                );
            }
        }
    }

    /// A stored asset keeps its currency, so ensuring it asks no provider,
    /// even when the caller sends no currency of its own.
    #[tokio::test]
    async fn ensure_assets_asks_no_provider_about_a_stored_asset() {
        use crate::activities::activities_service_tests::tests::MockActivityRepository;
        let stored = Asset {
            id: "aapl".into(),
            is_active: true,
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("AAPL".into()),
            instrument_exchange_mic: Some("XNAS".into()),
            instrument_key: Some("EQUITY:AAPL@XNAS".into()),
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".into(),
            ..Default::default()
        };
        let quotes = Arc::new(TestQuoteService {
            reject_provider_calls: true,
            ..Default::default()
        });
        let service = AssetService::new(
            Arc::new(TestAssetRepository::with_assets(vec![stored])),
            quotes.clone(),
        )
        .unwrap();
        let spec = AssetSpec {
            requested_quote_ccy: None,
            ..AssetSpec::market_instrument(
                "AAPL".into(),
                "AAPL".into(),
                Some("XNAS".into()),
                InstrumentType::Equity,
                "EUR".into(),
            )
        };

        let result = service
            .ensure_assets(vec![spec], &MockActivityRepository::default())
            .await
            .unwrap();

        assert!(result.created_ids.is_empty());
        assert_eq!(
            result.input_to_asset_id.get("EQUITY:AAPL@XNAS"),
            Some(&"aapl".to_string())
        );
        assert_eq!(result.assets["aapl"].quote_ccy, "USD");
    }

    /// Option contracts keep the broker's name and multiplier: enrichment asks
    /// no provider for their profile, and marks them done.
    #[tokio::test]
    async fn enrichment_asks_no_provider_about_an_option_contract() {
        let option = Asset {
            id: "aapl-call".into(),
            is_active: true,
            name: Some("Apple Inc.".into()),
            instrument_type: Some(InstrumentType::Option),
            instrument_symbol: Some("AAPL260116C00200000".into()),
            instrument_key: Some("OPTION:AAPL260116C00200000".into()),
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".into(),
            ..Default::default()
        };
        let quotes = Arc::new(TestQuoteService {
            reject_provider_calls: true,
            ..Default::default()
        });
        let service = AssetService::new(
            Arc::new(TestAssetRepository::with_assets(vec![option])),
            quotes.clone(),
        )
        .unwrap();

        let (enriched, _, failed) = service
            .enrich_assets(vec!["aapl-call".into()])
            .await
            .unwrap();

        assert_eq!((enriched, failed), (1, 0));
        assert!(quotes.profile_calls.lock().unwrap().is_empty());
        assert!(quotes.enriched.lock().unwrap().contains("aapl-call"));
        let asset = service.get_asset_by_id("aapl-call").unwrap();
        assert_eq!(asset.name.as_deref(), Some("Apple Inc."));
    }

    #[tokio::test]
    async fn bond_profile_failure_is_retryable_and_preserves_saved_metadata() {
        let asset = treasury_test_asset();
        let before = asset.metadata.clone();
        let repo = Arc::new(TestAssetRepository::with_assets(vec![asset]));
        let quotes = Arc::new(TestQuoteService::default());
        let service = AssetService::new(repo.clone(), quotes.clone()).unwrap();
        assert_eq!(
            service
                .enrich_assets(vec!["treasury".into()])
                .await
                .unwrap(),
            (0, 0, 1)
        );
        assert!(quotes.enriched.lock().unwrap().is_empty());
        assert_eq!(repo.get_by_id("treasury").unwrap().metadata, before);
        quotes
            .profiles
            .lock()
            .unwrap()
            .insert("US912810TH14".into(), bond_profile());
        assert_eq!(
            service
                .enrich_assets(vec!["treasury".into()])
                .await
                .unwrap(),
            (1, 0, 0)
        );
        let bond = repo.get_by_id("treasury").unwrap().bond_spec().unwrap();
        assert_eq!(bond.coupon_rate, Some(Decimal::new(4, 2)));
        // Conflicting saved coupon must not be certified by attaching the provider's type.
        assert_eq!(bond.treasury_type, None);
        assert!(bond.maturity_date.is_some());
        assert_eq!(
            service
                .enrich_assets(vec!["treasury".into()])
                .await
                .unwrap(),
            (0, 1, 0)
        );
    }

    #[tokio::test]
    async fn bond_profile_preserves_edits_made_during_fetch() {
        let repo = Arc::new(TestAssetRepository::with_assets(
            vec![treasury_test_asset()],
        ));
        let quotes = Arc::new(TestQuoteService::default());
        quotes
            .profiles
            .lock()
            .unwrap()
            .insert("US912810TH14".into(), bond_profile());
        *quotes.edit_during_fetch.lock().unwrap() = Some(repo.clone());
        let service = AssetService::new(repo.clone(), quotes).unwrap();
        service.enrich_asset_profile("treasury").await.unwrap();
        let asset = repo.get_by_id("treasury").unwrap();
        assert_eq!(
            asset.bond_spec().unwrap().coupon_rate,
            Some(Decimal::new(7, 2))
        );
        assert_eq!(asset.bond_spec().unwrap().treasury_type, None);
        assert_eq!(asset.notes.as_deref(), Some("User edit during fetch"));
        assert_eq!(asset.metadata.unwrap()["custom"], true);
    }

    #[test]
    fn bond_profile_fills_missing_fields_and_preserves_unknown_fields() {
        let mut metadata = Some(serde_json::json!({"custom": true, "bond": {"customBond": true}}));
        merge_bond_profile(
            Some("US912810TH14"),
            &mut metadata,
            &bond_profile().bond.unwrap(),
        )
        .unwrap();
        let value = metadata.unwrap();
        assert_eq!(value["custom"], true);
        assert_eq!(value["bond"]["customBond"], true);
        assert_eq!(value["bond"]["treasuryType"], "Bond");
        let bond: super::super::BondSpec = serde_json::from_value(value["bond"].clone()).unwrap();
        assert!(bond.to_quote_metadata().has_valid_treasury_terms());
    }

    #[test]
    fn bond_profile_rejects_conflicting_identifiers_without_mutation() {
        for symbol in ["US037833EZ91", "US912810TH14"] {
            let mut metadata = Some(serde_json::json!({"bond": {"isin": "US037833EZ91"}}));
            let before = metadata.clone();
            assert!(
                merge_bond_profile(Some(symbol), &mut metadata, &bond_profile().bond.unwrap())
                    .is_err()
            );
            assert_eq!(metadata, before);
        }
    }

    #[derive(Default)]
    struct TestAssetRepository {
        assets: Mutex<Vec<Asset>>,
        merge_report: Option<crate::assets::AssetMergeReport>,
    }

    impl TestAssetRepository {
        fn with_assets(assets: Vec<Asset>) -> Self {
            Self {
                assets: Mutex::new(assets),
                ..Default::default()
            }
        }
    }

    #[async_trait::async_trait]
    impl AssetRepositoryTrait for TestAssetRepository {
        async fn create(&self, new_asset: NewAsset) -> Result<Asset> {
            let now = Utc::now().naive_utc();
            let key_spec = AssetSpec {
                id: new_asset.id.clone(),
                display_code: new_asset.display_code.clone(),
                instrument_symbol: new_asset.instrument_symbol.clone(),
                instrument_exchange_mic: new_asset.instrument_exchange_mic.clone(),
                instrument_type: new_asset.instrument_type.clone(),
                broker_instrument_subtype: None,
                quote_ccy: new_asset.quote_ccy.clone(),
                requested_quote_ccy: None,
                kind: new_asset.kind.clone(),
                quote_mode: Some(new_asset.quote_mode),
                name: new_asset.name.clone(),
                provider_config: new_asset.provider_config.clone(),
                provider_id: new_asset.provider_id.clone(),
                provider_symbol: new_asset.provider_symbol.clone(),
                metadata: new_asset.metadata.clone(),
            };
            let asset = Asset {
                id: new_asset
                    .id
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                kind: new_asset.kind,
                name: new_asset.name,
                display_code: new_asset.display_code,
                notes: new_asset.notes,
                metadata: new_asset.metadata,
                is_active: new_asset.is_active,
                quote_mode: new_asset.quote_mode,
                quote_ccy: new_asset.quote_ccy,
                instrument_type: new_asset.instrument_type,
                instrument_symbol: new_asset.instrument_symbol,
                instrument_exchange_mic: new_asset.instrument_exchange_mic,
                instrument_key: key_spec.instrument_key(),
                provider_config: new_asset.provider_config,
                exchange_name: None,
                created_at: now,
                updated_at: now,
            };
            self.assets.lock().unwrap().push(asset.clone());
            Ok(asset)
        }

        async fn create_batch(&self, new_assets: Vec<NewAsset>) -> Result<Vec<Asset>> {
            let mut created = Vec::new();
            for asset in new_assets {
                created.push(self.create(asset).await?);
            }
            Ok(created)
        }

        async fn update_profile(
            &self,
            asset_id: &str,
            payload: UpdateAssetProfile,
        ) -> Result<Asset> {
            let mut assets = self.assets.lock().unwrap();
            let asset = assets
                .iter_mut()
                .find(|asset| asset.id == asset_id)
                .ok_or_else(|| Error::Asset(format!("Asset not found: {asset_id}")))?;
            asset.name = payload.name;
            asset.display_code = payload.display_code;
            asset.notes = (!payload.notes.is_empty()).then_some(payload.notes);
            if let Some(kind) = payload.kind {
                asset.kind = kind;
            }
            if let Some(quote_mode) = payload.quote_mode {
                asset.quote_mode = quote_mode;
            }
            if let Some(quote_ccy) = payload.quote_ccy {
                asset.quote_ccy = quote_ccy;
            }
            if let Some(instrument_type) = payload.instrument_type {
                asset.instrument_type = Some(instrument_type);
            }
            if payload.instrument_symbol.is_some() {
                asset.instrument_symbol = payload.instrument_symbol;
            }
            if let Some(mic) = payload.instrument_exchange_mic {
                asset.instrument_exchange_mic = mic;
            }
            asset.provider_config = payload.provider_config;
            if payload.metadata.is_some() {
                asset.metadata = payload.metadata;
            }
            asset.updated_at = Utc::now().naive_utc();
            Ok(asset.clone())
        }

        async fn update_quote_mode(&self, _asset_id: &str, _quote_mode: &str) -> Result<Asset> {
            unimplemented!()
        }

        fn get_by_id(&self, asset_id: &str) -> Result<Asset> {
            self.assets
                .lock()
                .unwrap()
                .iter()
                .find(|asset| asset.id == asset_id)
                .cloned()
                .ok_or_else(|| {
                    Error::Database(DatabaseError::NotFound(format!(
                        "Asset not found: {asset_id}"
                    )))
                })
        }

        fn list(&self) -> Result<Vec<Asset>> {
            Ok(self.assets.lock().unwrap().clone())
        }

        fn list_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
            Ok(self
                .assets
                .lock()
                .unwrap()
                .iter()
                .filter(|asset| asset_ids.contains(&asset.id))
                .cloned()
                .collect())
        }

        async fn delete(&self, _asset_id: &str) -> Result<()> {
            unimplemented!()
        }

        fn search_by_symbol(&self, query: &str) -> Result<Vec<Asset>> {
            let query = query.trim().to_uppercase();
            Ok(self
                .assets
                .lock()
                .unwrap()
                .iter()
                .filter(|asset| {
                    asset
                        .instrument_symbol
                        .as_deref()
                        .is_some_and(|symbol| symbol.to_uppercase().contains(&query))
                })
                .cloned()
                .collect())
        }

        fn find_by_instrument_key(&self, instrument_key: &str) -> Result<Option<Asset>> {
            Ok(self
                .assets
                .lock()
                .unwrap()
                .iter()
                .find(|asset| asset.instrument_key.as_deref() == Some(instrument_key))
                .cloned())
        }

        async fn cleanup_legacy_metadata(&self, _asset_id: &str) -> Result<()> {
            Ok(())
        }

        async fn deactivate(&self, _asset_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn reactivate(&self, _asset_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn copy_user_metadata(&self, _source_id: &str, _target_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn deactivate_orphaned_investments(&self) -> Result<Vec<String>> {
            Ok(Vec::new())
        }

        async fn merge_into(
            &self,
            survivor_id: &str,
            duplicate_id: &str,
        ) -> Result<crate::assets::AssetMergeReport> {
            if let Some(report) = &self.merge_report {
                return Ok(report.clone());
            }
            Ok(crate::assets::AssetMergeReport {
                survivor_id: survivor_id.to_string(),
                duplicate_id: duplicate_id.to_string(),
                activities_moved: 2,
                affected_account_ids: vec!["acc1".to_string()],
                currencies: vec!["CAD".to_string()],
                changed_taxonomy_ids: vec!["instrument_type".to_string()],
                ..Default::default()
            })
        }
    }

    #[derive(Default)]
    struct TestQuoteService {
        resolved_currency: Option<String>,
        results: Arc<Mutex<HashMap<String, Vec<SymbolSearchResult>>>>,
        profiles: Arc<Mutex<HashMap<String, ProviderProfile>>>,
        latest_quotes: Arc<Mutex<HashMap<String, Quote>>>,
        search_calls: Arc<Mutex<Vec<String>>>,
        profile_calls: Mutex<Vec<String>>,
        reject_provider_calls: bool,
        enriched: Mutex<HashSet<String>>,
        edit_during_fetch: Mutex<Option<Arc<TestAssetRepository>>>,
        edit_quote_ccy_during_fetch: Mutex<Option<(Arc<TestAssetRepository>, String)>>,
    }

    impl TestQuoteService {
        fn with_result(self, query: &str, results: Vec<SymbolSearchResult>) -> Self {
            self.results
                .lock()
                .unwrap()
                .insert(query.to_uppercase(), results);
            self
        }

        fn with_latest_quote(self, asset_id: &str, quote: Quote) -> Self {
            self.latest_quotes
                .lock()
                .unwrap()
                .insert(asset_id.to_string(), quote);
            self
        }
    }

    #[async_trait::async_trait]
    impl QuoteServiceTrait for TestQuoteService {
        fn get_latest_quote(&self, symbol: &str) -> Result<Quote> {
            self.latest_quotes
                .lock()
                .unwrap()
                .get(symbol)
                .cloned()
                .ok_or_else(|| Error::Asset(format!("No latest quote for {symbol}")))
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
            _requests: &[(String, chrono::NaiveDate)],
        ) -> Result<crate::quotes::SparseAssetMarketFacts> {
            Err(Error::Unexpected(
                "TestQuoteService::get_sparse_asset_market_facts should not be called".to_string(),
            ))
        }

        fn get_latest_quotes_snapshot(
            &self,
            _asset_ids: &[String],
        ) -> Result<HashMap<String, LatestQuoteSnapshot>> {
            unimplemented!()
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

        async fn update_quote(&self, _quote: Quote) -> Result<Quote> {
            unimplemented!()
        }

        async fn delete_quote(&self, _quote_id: &str) -> Result<()> {
            unimplemented!()
        }

        async fn bulk_upsert_quotes(&self, _quotes: Vec<Quote>) -> Result<usize> {
            unimplemented!()
        }

        async fn search_symbol(&self, query: &str) -> Result<Vec<SymbolSearchResult>> {
            self.search_symbol_with_currency(query, None).await
        }

        async fn search_symbol_with_currency(
            &self,
            query: &str,
            _account_currency: Option<&str>,
        ) -> Result<Vec<SymbolSearchResult>> {
            self.search_calls.lock().unwrap().push(query.to_string());
            Ok(self
                .results
                .lock()
                .unwrap()
                .get(&query.to_uppercase())
                .cloned()
                .unwrap_or_default())
        }

        async fn resolve_symbol_quote(
            &self,
            _symbol: &str,
            _mic: Option<&str>,
            _kind: Option<&InstrumentType>,
            _ccy: Option<&str>,
            _provider: Option<&str>,
            _provider_symbol: Option<&str>,
        ) -> Result<crate::quotes::ResolvedQuote> {
            assert!(
                !self.reject_provider_calls,
                "asset resolution must not fetch a quote"
            );
            Ok(crate::quotes::ResolvedQuote {
                currency: self.resolved_currency.clone(),
                ..Default::default()
            })
        }

        async fn get_asset_profile(
            &self,
            asset: &Asset,
        ) -> Result<super::super::assets_model::ProviderProfile> {
            assert!(
                !self.reject_provider_calls,
                "asset resolution must not fetch a profile"
            );
            self.profile_calls.lock().unwrap().push(asset.id.clone());
            if let Some(repo) = self.edit_during_fetch.lock().unwrap().take() {
                let mut assets = repo.assets.lock().unwrap();
                assets[0].metadata.as_mut().unwrap()["bond"]["couponRate"] =
                    serde_json::json!(0.07);
                assets[0].notes = Some("User edit during fetch".into());
            }
            if let Some((repo, quote_ccy)) = self.edit_quote_ccy_during_fetch.lock().unwrap().take()
            {
                let mut assets = repo.assets.lock().unwrap();
                assets[0].quote_ccy = quote_ccy;
            }
            let symbol = asset
                .instrument_symbol
                .as_deref()
                .or(asset.display_code.as_deref())
                .unwrap_or_default()
                .to_uppercase();
            self.profiles
                .lock()
                .unwrap()
                .get(&symbol)
                .cloned()
                .ok_or_else(|| Error::Asset(format!("No test profile for {symbol}")))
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
            Ok(Vec::new())
        }

        fn get_sync_state(&self, symbol: &str) -> Result<Option<QuoteSyncState>> {
            let mut state = QuoteSyncState::new(symbol.into(), "TEST".into());
            if self.enriched.lock().unwrap().contains(symbol) {
                state.mark_profile_enriched();
            }
            Ok(Some(state))
        }

        async fn mark_profile_enriched(&self, symbol: &str) -> Result<()> {
            self.enriched.lock().unwrap().insert(symbol.into());
            Ok(())
        }

        fn get_assets_needing_profile_enrichment(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(Vec::new())
        }

        fn get_sync_states_with_errors(&self) -> Result<Vec<QuoteSyncState>> {
            Ok(Vec::new())
        }

        async fn reset_sync_errors(&self, _asset_ids: &[String]) -> Result<()> {
            Ok(())
        }

        async fn reset_sync_state_for_profile_change(&self, _asset_id: &str) -> Result<()> {
            Ok(())
        }

        async fn update_position_status_from_holdings(
            &self,
            _current_holdings: &HashMap<String, rust_decimal::Decimal>,
        ) -> Result<()> {
            Ok(())
        }

        async fn get_providers_info(&self) -> Result<Vec<ProviderInfo>> {
            Ok(Vec::new())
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
            unimplemented!()
        }

        async fn import_quotes(
            &self,
            _quotes: Vec<QuoteImport>,
            _overwrite: bool,
        ) -> Result<Vec<QuoteImport>> {
            unimplemented!()
        }
    }

    fn import_input(symbol: &str, account_currency: &str) -> AssetResolutionInput {
        AssetResolutionInput {
            key: symbol.to_string(),
            source_symbol: symbol.to_string(),
            account_currency: account_currency.to_string(),
            activity_currency: Some(account_currency.to_string()),
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            quote_mode: None,
            isin: None,
            asset_id: None,
            provider_id: None,
            provider_symbol: None,
            name: None,
        }
    }

    fn yahoo_search_result(
        symbol: &str,
        canonical_symbol: &str,
        mic: &str,
        name: &str,
        currency: &str,
        provider_symbol: &str,
    ) -> SymbolSearchResult {
        SymbolSearchResult {
            symbol: symbol.to_string(),
            canonical_symbol: Some(canonical_symbol.to_string()),
            canonical_exchange_mic: Some(mic.to_string()),
            provider_id: Some("YAHOO".to_string()),
            provider_symbol: Some(provider_symbol.to_string()),
            short_name: name.to_string(),
            long_name: name.to_string(),
            exchange: mic.to_string(),
            exchange_mic: Some(mic.to_string()),
            exchange_name: None,
            quote_type: "EQUITY".to_string(),
            type_display: "Equity".to_string(),
            currency: Some(currency.to_string()),
            currency_source: Some("provider".to_string()),
            data_source: Some("YAHOO".to_string()),
            quote_mode: Some("MARKET".to_string()),
            is_existing: false,
            existing_asset_id: None,
            exact_match: false,
            index: String::new(),
            score: 1.0,
        }
    }

    /// An AMFI scheme as `MarketDataClient` converts the provider's result.
    fn amfi_search_result(code: &str, name: &str) -> SymbolSearchResult {
        SymbolSearchResult {
            symbol: code.to_string(),
            canonical_symbol: Some(code.to_string()),
            canonical_exchange_mic: None,
            provider_id: Some("AMFI".to_string()),
            provider_symbol: Some(code.to_string()),
            short_name: name.to_string(),
            long_name: name.to_string(),
            exchange: "AMFI".to_string(),
            exchange_mic: None,
            exchange_name: None,
            quote_type: "MUTUALFUND".to_string(),
            type_display: String::new(),
            currency: Some("INR".to_string()),
            currency_source: Some("provider".to_string()),
            data_source: Some("AMFI".to_string()),
            quote_mode: Some("MARKET".to_string()),
            is_existing: false,
            existing_asset_id: None,
            exact_match: false,
            index: String::new(),
            score: 0.0,
        }
    }

    fn test_asset_service(assets: Vec<Asset>, quote_service: TestQuoteService) -> AssetService {
        AssetService::new(
            Arc::new(TestAssetRepository::with_assets(assets)),
            Arc::new(quote_service),
        )
        .unwrap()
    }

    #[test]
    fn get_asset_profile_normalizes_latest_quote_unit_market_price() {
        let asset = Asset {
            id: "asset-cty-lse".to_string(),
            kind: AssetKind::Investment,
            quote_mode: QuoteMode::Market,
            quote_ccy: "GBp".to_string(),
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
            ..Default::default()
        };
        let quote = Quote {
            id: "quote-cty".to_string(),
            asset_id: asset.id.clone(),
            timestamp: Utc::now(),
            close: Decimal::new(565, 0),
            currency: "GBp".to_string(),
            created_at: Utc::now(),
            ..Default::default()
        };
        let service = test_asset_service(
            vec![asset],
            TestQuoteService::default().with_latest_quote("asset-cty-lse", quote),
        );

        let profile = service.get_asset_profile("asset-cty-lse").unwrap();

        assert_eq!(profile.asset.quote_ccy, "GBp");
        assert_eq!(profile.valuation_market_price, Some(Decimal::new(565, 2)));
        assert_eq!(profile.valuation_market_currency.as_deref(), Some("GBP"));

        let value = serde_json::to_value(profile).unwrap();
        assert_eq!(value["quoteCcy"], serde_json::json!("GBp"));
        assert_eq!(value["valuationMarketCurrency"], serde_json::json!("GBP"));
        assert!(value.get("valuationMarketPrice").is_some());
    }

    #[tokio::test]
    async fn create_asset_preserves_an_unknown_suffix_in_the_identity_key() {
        let service = test_asset_service(Vec::new(), TestQuoteService::default());

        let asset = service
            .create_asset(NewAsset {
                kind: AssetKind::Investment,
                name: Some("Unknown venue security".to_string()),
                display_code: Some("abc.zz".to_string()),
                is_active: true,
                quote_mode: QuoteMode::Market,
                quote_ccy: "usd".to_string(),
                instrument_type: Some(InstrumentType::Equity),
                instrument_symbol: Some("abc.zz".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();

        assert_eq!(asset.display_code.as_deref(), Some("ABC.ZZ"));
        assert_eq!(asset.instrument_symbol.as_deref(), Some("ABC.ZZ"));
        assert_eq!(asset.instrument_exchange_mic, None);
        assert_eq!(asset.instrument_key.as_deref(), Some("EQUITY:ABC.ZZ"));
    }

    #[tokio::test]
    async fn create_asset_accepts_an_iso_only_mic_without_inventing_a_provider_rule() {
        let service = test_asset_service(Vec::new(), TestQuoteService::default());

        let asset = service
            .create_asset(NewAsset {
                kind: AssetKind::Investment,
                name: Some("ISO-only venue security".to_string()),
                display_code: Some("abc.zz".to_string()),
                is_active: true,
                quote_mode: QuoteMode::Market,
                quote_ccy: "usd".to_string(),
                instrument_type: Some(InstrumentType::Equity),
                instrument_symbol: Some("abc.zz".to_string()),
                instrument_exchange_mic: Some("21xx".to_string()),
                ..Default::default()
            })
            .await
            .unwrap();

        assert_eq!(asset.instrument_symbol.as_deref(), Some("ABC.ZZ"));
        assert_eq!(asset.instrument_exchange_mic.as_deref(), Some("21XX"));
        assert_eq!(asset.instrument_key.as_deref(), Some("EQUITY:ABC.ZZ@21XX"));
        assert_eq!(asset.provider_config, None);
    }

    #[tokio::test]
    async fn an_asset_cannot_change_between_investment_and_alternative() {
        let profile = |kind: AssetKind| UpdateAssetProfile {
            name: Some("Holding".to_string()),
            display_code: Some("HOLD".to_string()),
            notes: String::new(),
            kind: Some(kind),
            quote_mode: Some(QuoteMode::Manual),
            quote_ccy: Some("USD".to_string()),
            instrument_type: None,
            instrument_symbol: None,
            instrument_exchange_mic: None,
            provider_config: None,
            metadata: None,
        };
        for (from, to, allowed) in [
            (AssetKind::Investment, AssetKind::Property, false),
            (AssetKind::Property, AssetKind::Investment, false),
            (AssetKind::PrivateEquity, AssetKind::Other, false),
            (AssetKind::Investment, AssetKind::PrivateEquity, true),
            (AssetKind::Property, AssetKind::Vehicle, true),
        ] {
            let existing = Asset {
                id: "holding".to_string(),
                kind: from.clone(),
                name: Some("Holding".to_string()),
                display_code: Some("HOLD".to_string()),
                is_active: true,
                quote_mode: QuoteMode::Manual,
                quote_ccy: "USD".to_string(),
                ..Default::default()
            };
            let service = test_asset_service(vec![existing], TestQuoteService::default());

            let updated = service
                .update_asset_profile("holding", profile(to.clone()))
                .await;

            assert_eq!(updated.is_ok(), allowed, "{from:?} -> {to:?}: {updated:?}");
        }
    }

    #[tokio::test]
    async fn update_asset_profile_normalizes_explicit_exchange_correction() {
        let existing = Asset {
            id: "legacy-cboe-asset".to_string(),
            kind: AssetKind::Investment,
            name: Some("Legacy Cboe asset".to_string()),
            display_code: Some("VWRPL.XC".to_string()),
            is_active: true,
            quote_mode: QuoteMode::Market,
            quote_ccy: "GBP".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("VWRPL.XC".to_string()),
            instrument_exchange_mic: Some("CXE".to_string()),
            created_at: Utc::now().naive_utc(),
            updated_at: Utc::now().naive_utc(),
            ..Default::default()
        };
        let service = test_asset_service(vec![existing], TestQuoteService::default());

        let asset = service
            .update_asset_profile(
                "legacy-cboe-asset",
                UpdateAssetProfile {
                    name: Some("Legacy Cboe asset".to_string()),
                    display_code: Some("VWRPL.XC".to_string()),
                    notes: String::new(),
                    kind: Some(AssetKind::Investment),
                    quote_mode: Some(QuoteMode::Market),
                    quote_ccy: Some("GBP".to_string()),
                    instrument_type: Some(InstrumentType::Equity),
                    instrument_symbol: Some("VWRPL.XC".to_string()),
                    instrument_exchange_mic: Some(Some(" bcxe ".to_string())),
                    provider_config: None,
                    metadata: None,
                },
            )
            .await
            .unwrap();

        assert_eq!(asset.display_code.as_deref(), Some("VWRPL"));
        assert_eq!(asset.instrument_symbol.as_deref(), Some("VWRPL"));
        assert_eq!(asset.instrument_exchange_mic.as_deref(), Some("BCXE"));
    }

    #[tokio::test]
    async fn update_asset_profile_preserves_legacy_mic_when_canonical_twin_exists() {
        let now = Utc::now().naive_utc();
        let legacy = Asset {
            id: "legacy-cboe-asset".to_string(),
            kind: AssetKind::Investment,
            name: Some("Legacy Cboe asset".to_string()),
            display_code: Some("VWRP".to_string()),
            is_active: true,
            quote_mode: QuoteMode::Market,
            quote_ccy: "GBP".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("VWRP".to_string()),
            instrument_exchange_mic: Some("CXE".to_string()),
            instrument_key: Some("EQUITY:VWRP@CXE".to_string()),
            created_at: now,
            updated_at: now,
            ..Default::default()
        };
        let canonical_twin = Asset {
            id: "canonical-cboe-asset".to_string(),
            kind: AssetKind::Investment,
            name: Some("Canonical Cboe asset".to_string()),
            display_code: Some("VWRP".to_string()),
            is_active: true,
            quote_mode: QuoteMode::Market,
            quote_ccy: "GBP".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("VWRP".to_string()),
            instrument_exchange_mic: Some("BCXE".to_string()),
            instrument_key: Some("EQUITY:VWRP@BCXE".to_string()),
            created_at: now,
            updated_at: now,
            ..Default::default()
        };
        let service = test_asset_service(vec![legacy, canonical_twin], TestQuoteService::default());

        let asset = service
            .update_asset_profile(
                "legacy-cboe-asset",
                UpdateAssetProfile {
                    name: Some("Renamed legacy asset".to_string()),
                    display_code: Some("VWRP".to_string()),
                    notes: "edited notes".to_string(),
                    kind: Some(AssetKind::Investment),
                    quote_mode: Some(QuoteMode::Market),
                    quote_ccy: Some("GBP".to_string()),
                    instrument_type: Some(InstrumentType::Equity),
                    instrument_symbol: Some("VWRP".to_string()),
                    instrument_exchange_mic: Some(Some("CXE".to_string())),
                    provider_config: None,
                    metadata: None,
                },
            )
            .await
            .unwrap();

        assert_eq!(asset.name.as_deref(), Some("Renamed legacy asset"));
        assert_eq!(asset.notes.as_deref(), Some("edited notes"));
        assert_eq!(asset.instrument_exchange_mic.as_deref(), Some("CXE"));
    }

    #[tokio::test]
    async fn update_asset_profile_preserves_unedited_legacy_identity_without_twin() {
        for mic in [None, Some("CXE"), Some(" cxe "), Some(" ")] {
            let existing = Asset {
                id: "legacy".to_string(),
                display_code: Some("VWRPL.XC".to_string()),
                instrument_symbol: Some("VWRPL.XC".to_string()),
                instrument_exchange_mic: Some("CXE".to_string()),
                instrument_type: Some(InstrumentType::Equity),
                instrument_key: Some("EQUITY:VWRPL.XC@CXE".to_string()),
                quote_ccy: "GBP".to_string(),
                ..Default::default()
            };
            let service = test_asset_service(vec![existing], TestQuoteService::default());
            let asset = service
                .update_asset_profile(
                    "legacy",
                    UpdateAssetProfile {
                        name: Some("Renamed".to_string()),
                        notes: "New notes".to_string(),
                        display_code: Some("VWRPL.XC".to_string()),
                        instrument_exchange_mic: mic.map(|mic| Some(mic.to_string())),
                        instrument_symbol: None,
                        kind: None,
                        quote_mode: None,
                        quote_ccy: None,
                        instrument_type: None,
                        provider_config: None,
                        metadata: None,
                    },
                )
                .await
                .unwrap();
            assert_eq!(asset.name.as_deref(), Some("Renamed"));
            assert_eq!(asset.notes.as_deref(), Some("New notes"));
            assert_eq!(asset.instrument_symbol.as_deref(), Some("VWRPL.XC"));
            assert_eq!(asset.instrument_exchange_mic.as_deref(), Some("CXE"));
        }
    }

    #[test]
    fn preview_asset_profile_update_names_the_colliding_asset_and_writes_nothing() {
        let existing = Asset {
            id: "original".to_string(),
            name: Some("Original".to_string()),
            display_code: Some("ABC".to_string()),
            instrument_symbol: Some("ABC".to_string()),
            instrument_exchange_mic: Some("XNYS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "USD".to_string(),
            ..Default::default()
        };
        let twin = Asset {
            id: "twin".to_string(),
            instrument_exchange_mic: Some("XNAS".to_string()),
            instrument_key: Some("EQUITY:ABC@XNAS".to_string()),
            ..existing.clone()
        };
        let service = test_asset_service(vec![existing, twin], TestQuoteService::default());
        let profile = |mic: &str| UpdateAssetProfile {
            name: Some("Original".to_string()),
            notes: String::new(),
            instrument_exchange_mic: Some(Some(format!(" {} ", mic.to_lowercase()))),
            display_code: None,
            instrument_symbol: None,
            kind: None,
            quote_mode: None,
            quote_ccy: None,
            instrument_type: None,
            provider_config: None,
            metadata: None,
        };

        let collision = service
            .preview_asset_profile_update("original", profile("XNAS"))
            .unwrap();
        assert_eq!(
            collision.conflicting_asset.map(|asset| asset.id).as_deref(),
            Some("twin")
        );
        assert_eq!(
            collision
                .profile
                .instrument_exchange_mic
                .clone()
                .flatten()
                .as_deref(),
            Some("XNAS")
        );

        let free = service
            .preview_asset_profile_update("original", profile("XLON"))
            .unwrap();
        assert!(free.conflicting_asset.is_none());
        assert_eq!(
            free.profile
                .instrument_exchange_mic
                .clone()
                .flatten()
                .as_deref(),
            Some("XLON")
        );
        assert_eq!(free.profile.quote_ccy.as_deref(), Some("GBp"));
        let unchanged = service.asset_repository.get_by_id("original").unwrap();
        assert_eq!(unchanged.instrument_exchange_mic.as_deref(), Some("XNYS"));
    }

    #[tokio::test]
    async fn update_asset_profile_rejects_exchange_collision_without_changing_either_asset() {
        for (old_mic, target_mic) in [
            (Some("CXE"), "BCXE"),
            (Some("XNYS"), "XNAS"),
            (None, "XTSE"),
        ] {
            let existing = Asset {
                id: "original".to_string(),
                name: Some("Original".to_string()),
                display_code: Some("ABC".to_string()),
                instrument_symbol: Some("ABC".to_string()),
                instrument_exchange_mic: old_mic.map(str::to_string),
                instrument_type: Some(InstrumentType::Equity),
                quote_ccy: "USD".to_string(),
                ..Default::default()
            };
            let twin = Asset {
                id: "twin".to_string(),
                instrument_exchange_mic: Some(target_mic.to_string()),
                instrument_key: Some(format!("EQUITY:ABC@{target_mic}")),
                ..existing.clone()
            };
            let service = test_asset_service(vec![existing, twin], TestQuoteService::default());
            let error = service
                .update_asset_profile(
                    "original",
                    UpdateAssetProfile {
                        name: Some("Should not save".to_string()),
                        notes: "Should not save".to_string(),
                        instrument_exchange_mic: Some(Some(target_mic.to_string())),
                        display_code: None,
                        instrument_symbol: None,
                        kind: None,
                        quote_mode: None,
                        quote_ccy: None,
                        instrument_type: None,
                        provider_config: None,
                        metadata: None,
                    },
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::ConstraintViolation(_)));
            assert!(error.to_string().contains("ASSET_IDENTITY_CONFLICT"));
            let unchanged = service.asset_repository.get_by_id("original").unwrap();
            assert_eq!(unchanged.name.as_deref(), Some("Original"));
            assert_eq!(unchanged.notes, None);
            assert_eq!(unchanged.instrument_exchange_mic.as_deref(), old_mic);
            let twin = service.asset_repository.get_by_id("twin").unwrap();
            assert_eq!(twin.name.as_deref(), Some("Original"));
            assert_eq!(
                twin.instrument_key,
                Some(format!("EQUITY:ABC@{target_mic}"))
            );
        }
    }

    fn oaa1_on_stuttgart() -> Asset {
        Asset {
            id: "oaa1".to_string(),
            name: Some("Power Metals Corp.".to_string()),
            display_code: Some("OAA1".to_string()),
            instrument_symbol: Some("OAA1".to_string()),
            instrument_exchange_mic: Some("XSTU".to_string()),
            instrument_key: Some("EQUITY:OAA1@XSTU".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            kind: AssetKind::Investment,
            quote_mode: QuoteMode::Market,
            quote_ccy: "EUR".to_string(),
            ..Default::default()
        }
    }

    fn exchange_update(
        instrument_exchange_mic: Option<Option<String>>,
        quote_ccy: &str,
    ) -> UpdateAssetProfile {
        UpdateAssetProfile {
            name: Some("Power Metals Corp.".to_string()),
            notes: String::new(),
            instrument_exchange_mic,
            display_code: None,
            instrument_symbol: None,
            kind: None,
            quote_mode: None,
            quote_ccy: Some(quote_ccy.to_string()),
            instrument_type: None,
            provider_config: None,
            metadata: None,
        }
    }

    #[test]
    fn exchange_mic_update_tells_a_clear_from_an_omission() {
        let cleared: UpdateAssetProfile = serde_json::from_value(
            serde_json::json!({ "notes": "", "instrumentExchangeMic": null }),
        )
        .unwrap();
        assert_eq!(cleared.instrument_exchange_mic, Some(None));
        let omitted: UpdateAssetProfile =
            serde_json::from_value(serde_json::json!({ "notes": "" })).unwrap();
        assert_eq!(omitted.instrument_exchange_mic, None);
        let set: UpdateAssetProfile = serde_json::from_value(
            serde_json::json!({ "notes": "", "instrumentExchangeMic": "XNAS" }),
        )
        .unwrap();
        assert_eq!(set.instrument_exchange_mic, Some(Some("XNAS".to_string())));
    }

    /// Clearing the exchange re-keys the asset in place, so its activities and
    /// quotes stay with it.
    #[tokio::test]
    async fn update_asset_profile_clears_the_exchange() {
        let service = test_asset_service(vec![oaa1_on_stuttgart()], TestQuoteService::default());

        let preview = service
            .preview_asset_profile_update("oaa1", exchange_update(Some(None), "USD"))
            .unwrap();
        assert!(preview.conflicting_asset.is_none());
        assert_eq!(preview.profile.instrument_exchange_mic, Some(None));

        let asset = service
            .update_asset_profile("oaa1", exchange_update(Some(None), "USD"))
            .await
            .unwrap();
        assert_eq!(asset.id, "oaa1");
        assert_eq!(asset.instrument_exchange_mic, None);
        assert_eq!(asset.instrument_symbol.as_deref(), Some("OAA1"));
        assert_eq!(asset.quote_ccy, "USD");
    }

    /// A cleared exchange doesn't turn a ticker's `.X` into a venue: `ZAAA.F`
    /// on Cboe Canada is a share class, not a Frankfurt listing.
    #[tokio::test]
    async fn update_asset_profile_clear_keeps_a_suffixed_ticker_as_stored() {
        let hedged_class = Asset {
            id: "zaaa".to_string(),
            display_code: Some("ZAAA.F".to_string()),
            instrument_symbol: Some("ZAAA.F".to_string()),
            instrument_exchange_mic: Some("NEOE".to_string()),
            instrument_key: Some("EQUITY:ZAAA.F@NEOE".to_string()),
            quote_ccy: "CAD".to_string(),
            ..oaa1_on_stuttgart()
        };
        let service = test_asset_service(vec![hedged_class], TestQuoteService::default());

        let asset = service
            .update_asset_profile("zaaa", exchange_update(Some(None), "CAD"))
            .await
            .unwrap();
        assert_eq!(asset.instrument_symbol.as_deref(), Some("ZAAA.F"));
        assert_eq!(asset.display_code.as_deref(), Some("ZAAA.F"));
        assert_eq!(asset.instrument_exchange_mic, None);
    }

    /// Clearing an exchange set on an FX pair by mistake keeps the pair's
    /// symbol; it doesn't take the display code.
    #[tokio::test]
    async fn update_asset_profile_clear_keeps_an_fx_pair_symbol() {
        let pair = Asset {
            id: "eurusd".to_string(),
            display_code: Some("EUR/USD".to_string()),
            instrument_symbol: Some("EUR".to_string()),
            instrument_exchange_mic: Some("XNAS".to_string()),
            instrument_type: Some(InstrumentType::Fx),
            instrument_key: Some("FX:EUR/USD".to_string()),
            kind: AssetKind::Fx,
            quote_ccy: "USD".to_string(),
            ..oaa1_on_stuttgart()
        };
        let service = test_asset_service(vec![pair], TestQuoteService::default());
        let mut update = exchange_update(Some(None), "USD");
        update.display_code = Some("EUR/USD".to_string());

        let asset = service
            .update_asset_profile("eurusd", update)
            .await
            .unwrap();
        assert_eq!(asset.instrument_symbol.as_deref(), Some("EUR"));
        assert_eq!(asset.instrument_exchange_mic, None);
    }

    #[test]
    fn metadata_only_update_leaves_the_exchange_alone() {
        let without_exchange = Asset {
            instrument_exchange_mic: None,
            ..oaa1_on_stuttgart()
        };
        assert_eq!(
            UpdateAssetProfile::metadata_only(&without_exchange, serde_json::json!({}))
                .instrument_exchange_mic,
            None
        );
        assert_eq!(
            UpdateAssetProfile::metadata_only(&oaa1_on_stuttgart(), serde_json::json!({}))
                .instrument_exchange_mic,
            Some(Some("XSTU".to_string()))
        );
    }

    #[tokio::test]
    async fn update_asset_profile_keeps_the_exchange_when_the_update_leaves_it_out() {
        let service = test_asset_service(vec![oaa1_on_stuttgart()], TestQuoteService::default());

        let asset = service
            .update_asset_profile("oaa1", exchange_update(None, "EUR"))
            .await
            .unwrap();
        assert_eq!(asset.instrument_exchange_mic.as_deref(), Some("XSTU"));
    }

    #[tokio::test]
    async fn update_asset_profile_refuses_a_clear_onto_an_existing_bare_asset() {
        let bare = Asset {
            id: "oaa1-bare".to_string(),
            instrument_exchange_mic: None,
            instrument_key: Some("EQUITY:OAA1".to_string()),
            quote_ccy: "USD".to_string(),
            ..oaa1_on_stuttgart()
        };
        let service =
            test_asset_service(vec![oaa1_on_stuttgart(), bare], TestQuoteService::default());

        let error = service
            .update_asset_profile("oaa1", exchange_update(Some(None), "USD"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("ASSET_IDENTITY_CONFLICT"));
        let unchanged = service.asset_repository.get_by_id("oaa1").unwrap();
        assert_eq!(unchanged.instrument_exchange_mic.as_deref(), Some("XSTU"));
    }

    /// Without a venue, a search hit reports its listing's currency, which
    /// broker sync checks against the activity's before using the venue.
    #[tokio::test]
    async fn resolve_import_reports_a_searched_listing_in_its_own_currency() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "OAA1",
                vec![yahoo_search_result(
                    "OAA1.SG",
                    "OAA1",
                    "XSTU",
                    "Power Metals Corp.",
                    "EUR",
                    "OAA1.SG",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("OAA1", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.exchange_mic.as_deref(), Some("XSTU"));
        assert_eq!(output.quote_ccy.as_deref(), Some("EUR"));
        assert_eq!(output.existing_asset_id, None);
    }

    /// Once the user clears the exchange and prices the asset in the activity
    /// currency, the next resolution finds it before any search runs.
    #[tokio::test]
    async fn resolve_import_finds_an_asset_whose_exchange_was_cleared_without_searching() {
        let cleared = Asset {
            instrument_exchange_mic: None,
            instrument_key: Some("EQUITY:OAA1".to_string()),
            quote_ccy: "USD".to_string(),
            ..oaa1_on_stuttgart()
        };
        let quote_service = TestQuoteService::default().with_result(
            "OAA1",
            vec![yahoo_search_result(
                "OAA1.SG",
                "OAA1",
                "XSTU",
                "Power Metals Corp.",
                "EUR",
                "OAA1.SG",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![cleared], quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("OAA1", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.existing_asset_id.as_deref(), Some("oaa1"));
        assert_eq!(output.exchange_mic, None);
        assert!(search_calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn update_asset_profile_preserves_pair_key_on_unrelated_edit() {
        for instrument_type in [InstrumentType::Crypto, InstrumentType::Fx] {
            let existing = Asset {
                id: "original".to_string(),
                display_code: Some("USD/eur".to_string()),
                instrument_symbol: Some("USD".to_string()),
                instrument_type: Some(instrument_type.clone()),
                quote_mode: QuoteMode::Market,
                quote_ccy: "eur".to_string(),
                ..Default::default()
            };
            let twin = Asset {
                id: "twin".to_string(),
                quote_ccy: "EUR".to_string(),
                instrument_key: Some(format!("{}:USD/EUR", instrument_type.as_db_str())),
                ..existing.clone()
            };
            let service = test_asset_service(vec![existing, twin], TestQuoteService::default());
            let payload = serde_json::from_value(serde_json::json!({
                "name": "Renamed",
                "notes": "Edited",
                "displayCode": "USD/eur",
                "quoteCcy": "EUR"
            }))
            .unwrap();
            let asset = service
                .update_asset_profile("original", payload)
                .await
                .unwrap();
            assert_eq!(asset.name.as_deref(), Some("Renamed"));
            assert_eq!(asset.instrument_symbol.as_deref(), Some("USD"));
            assert_eq!(asset.quote_ccy, "eur");
        }
    }

    #[tokio::test]
    async fn update_asset_profile_checks_exact_persisted_pair_currency() {
        for instrument_type in [InstrumentType::Crypto, InstrumentType::Fx] {
            for quote_mode in [QuoteMode::Manual, QuoteMode::Market] {
                for twin_ccy in ["eur", "EUR"] {
                    let existing = Asset {
                        id: "original".to_string(),
                        instrument_symbol: Some("USD".to_string()),
                        instrument_type: Some(instrument_type.clone()),
                        quote_mode,
                        quote_ccy: "JPY".to_string(),
                        ..Default::default()
                    };
                    let twin = Asset {
                        id: "twin".to_string(),
                        quote_ccy: twin_ccy.to_string(),
                        instrument_key: Some(format!(
                            "{}:USD/{twin_ccy}",
                            instrument_type.as_db_str()
                        )),
                        ..existing.clone()
                    };
                    let service =
                        test_asset_service(vec![existing, twin], TestQuoteService::default());
                    let payload = serde_json::from_value(serde_json::json!({
                        "notes": "Edited", "quoteCcy": "eur"
                    }))
                    .unwrap();
                    let result = service.update_asset_profile("original", payload).await;
                    let persisted_ccy = if quote_mode == QuoteMode::Market {
                        "EUR"
                    } else {
                        "eur"
                    };
                    if twin_ccy == persisted_ccy {
                        assert!(matches!(result, Err(Error::ConstraintViolation(_))));
                        assert_eq!(
                            service
                                .asset_repository
                                .get_by_id("original")
                                .unwrap()
                                .quote_ccy,
                            "JPY"
                        );
                    } else {
                        assert_eq!(result.unwrap().quote_ccy, persisted_ccy);
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn resolve_import_preserves_unknown_suffix_without_provider_confirmation() {
        let quote_service = TestQuoteService::default();
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(Vec::new(), quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("ABC.ZZ", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["ABC.ZZ"]);
        assert_eq!(output.canonical_symbol.as_deref(), Some("ABC.ZZ"));
        assert_eq!(output.exchange_mic, None);
        assert_eq!(output.review_symbol.as_deref(), Some("ABC.ZZ"));
        assert_eq!(output.provider_symbol, None);

        let draft = output.draft.expect("draft for unresolved venue suffix");
        assert_eq!(draft.instrument_symbol.as_deref(), Some("ABC.ZZ"));
        assert_eq!(draft.instrument_exchange_mic, None);
        let spec = AssetSpec::market_instrument(
            draft.display_code.unwrap(),
            draft.instrument_symbol.unwrap(),
            draft.instrument_exchange_mic,
            draft.instrument_type.unwrap(),
            draft.quote_ccy,
        );
        assert_eq!(spec.instrument_key().as_deref(), Some("EQUITY:ABC.ZZ"));
    }

    #[tokio::test]
    async fn resolve_import_rejects_a_rewritten_unknown_suffix_result() {
        for (input, provider_symbol) in [("BAC.PB", "BAC-PB"), ("FOO.AE", "FOO-AE")] {
            let service = test_asset_service(
                Vec::new(),
                TestQuoteService::default().with_result(
                    input,
                    vec![yahoo_search_result(
                        provider_symbol,
                        provider_symbol,
                        "XNYS",
                        "Different security",
                        "USD",
                        provider_symbol,
                    )],
                ),
            );

            let output = service
                .resolve_import_asset_inputs(vec![import_input(input, "USD")])
                .await
                .unwrap()
                .pop()
                .unwrap();

            assert_eq!(output.canonical_symbol.as_deref(), Some(input));
            assert_eq!(output.exchange_mic, None);
            assert_eq!(output.provider_symbol, None);
            let draft = output
                .draft
                .expect("unresolved input remains a local draft");
            assert_eq!(draft.instrument_symbol.as_deref(), Some(input));
            assert_eq!(draft.instrument_exchange_mic, None);
            let spec = AssetSpec::market_instrument(
                draft.display_code.unwrap(),
                draft.instrument_symbol.unwrap(),
                draft.instrument_exchange_mic,
                draft.instrument_type.unwrap(),
                draft.quote_ccy,
            );
            assert_eq!(spec.instrument_key(), Some(format!("EQUITY:{input}")));
        }
    }

    #[tokio::test]
    async fn resolve_import_accepts_exact_provider_confirmation_for_unknown_suffix() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "ABC.ZZ",
                vec![yahoo_search_result(
                    "ABC.ZZ",
                    "ABC",
                    "XNAS",
                    "Confirmed security",
                    "USD",
                    "ABC.ZZ",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("ABC.ZZ", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("ABC"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNAS"));
        assert_eq!(output.provider_symbol.as_deref(), Some("ABC.ZZ"));
        let draft = output.draft.expect("provider-confirmed draft");
        assert_eq!(
            draft.provider_config,
            Some(serde_json::json!({
                "preferred_provider": "YAHOO",
                "overrides": {
                    "YAHOO": {
                        "type": "equity_symbol",
                        "symbol": "ABC.ZZ"
                    }
                }
            }))
        );
        let spec = AssetSpec::market_instrument(
            draft.display_code.unwrap(),
            draft.instrument_symbol.unwrap(),
            draft.instrument_exchange_mic,
            draft.instrument_type.unwrap(),
            draft.quote_ccy,
        );
        assert_eq!(spec.instrument_key().as_deref(), Some("EQUITY:ABC@XNAS"));
    }

    fn mutual_fund_search_result() -> SymbolSearchResult {
        SymbolSearchResult {
            quote_type: "MUTUALFUND".to_string(),
            type_display: "Mutual Fund".to_string(),
            ..yahoo_search_result(
                "0P0000ABCD.BO",
                "0P0000ABCD",
                "XBOM",
                "Example Corporate Bond Fund",
                "INR",
                "0P0000ABCD.BO",
            )
        }
    }

    #[tokio::test]
    async fn resolve_import_keeps_the_provider_quote_type_on_a_new_fund_draft() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default()
                .with_result("0P0000ABCD.BO", vec![mutual_fund_search_result()]),
        );

        let draft = service
            .resolve_import_asset_inputs(vec![import_input("0P0000ABCD.BO", "INR")])
            .await
            .unwrap()
            .pop()
            .unwrap()
            .draft
            .expect("new fund draft");

        assert_eq!(draft.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(draft.instrument_type_label.as_deref(), Some("MUTUALFUND"));
    }

    #[tokio::test]
    async fn resolve_import_omits_a_provider_quote_type_that_maps_to_another_type() {
        // A listed commodity product resolves to Equity, not to its COMMODITY quote type.
        let result = SymbolSearchResult {
            quote_type: "COMMODITY".to_string(),
            type_display: "Commodity".to_string(),
            ..yahoo_search_result("GLD", "GLD", "ARCX", "Example Gold Trust", "USD", "GLD")
        };
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("GLD", vec![result]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("GLD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.provider_symbol.as_deref(), Some("GLD"));
        let draft = output.draft.expect("new listed commodity draft");
        assert_eq!(draft.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(draft.instrument_type_label, None);
    }

    #[tokio::test]
    async fn resolve_import_persists_bare_provider_confirmation_for_iso_only_mic() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "ABC",
                vec![yahoo_search_result(
                    "ABC",
                    "ABC",
                    "21XX",
                    "Confirmed ISO-only venue security",
                    "USD",
                    "ABC",
                )],
            ),
        );
        let mut input = import_input("ABC", "USD");
        input.exchange_mic = Some("21XX".to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("ABC"));
        assert_eq!(output.exchange_mic.as_deref(), Some("21XX"));
        let draft = output.draft.expect("provider-confirmed ISO-only draft");
        assert_eq!(
            draft.provider_config,
            Some(serde_json::json!({
                "preferred_provider": "YAHOO",
                "overrides": {
                    "YAHOO": {
                        "type": "equity_symbol",
                        "symbol": "ABC"
                    }
                }
            }))
        );
    }

    #[tokio::test]
    async fn resolve_import_normalizes_legacy_exchange_before_provider_matching() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "VWRPL.XC",
                vec![yahoo_search_result(
                    "VWRPL.XC",
                    "VWRPL",
                    "BCXE",
                    "Vanguard FTSE All-World UCITS ETF",
                    "GBP",
                    "VWRPL.XC",
                )],
            ),
        );
        let mut input = import_input("VWRPL.XC", "GBP");
        input.exchange_mic = Some("CXE".to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("VWRPL"));
        assert_eq!(output.exchange_mic.as_deref(), Some("BCXE"));
        assert_eq!(output.provider_symbol.as_deref(), Some("VWRPL.XC"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_returns_canonical_xetra_draft() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "APC.DE",
                vec![yahoo_search_result(
                    "APC.DE",
                    "APC",
                    "XETR",
                    "Apple Inc.",
                    "EUR",
                    "APC.DE",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("APC.DE", "EUR")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("APC"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(output.quote_ccy.as_deref(), Some("EUR"));
        assert_eq!(output.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(output.provider_symbol.as_deref(), Some("APC.DE"));
        assert_eq!(output.review_symbol.as_deref(), Some("APC.DE"));
        assert_eq!(output.existing_asset_id, None);

        let draft = output.draft.expect("new XETRA asset draft");
        assert_eq!(draft.display_code.as_deref(), Some("APC"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("APC"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(draft.provider_config, None);
        assert_eq!(draft.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(draft.provider_symbol.as_deref(), Some("APC.DE"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_preserves_lse_provider_display_name() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "VOD.L",
                vec![yahoo_search_result(
                    "VOD.L",
                    "VOD",
                    "XLON",
                    "Vodafone Group Public Limited Company",
                    "GBp",
                    "VOD.L",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("VOD.L", "GBp")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("VOD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(output.quote_ccy.as_deref(), Some("GBp"));
        assert_eq!(output.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(output.provider_symbol.as_deref(), Some("VOD.L"));
        assert_eq!(output.review_symbol.as_deref(), Some("VOD.L"));
        assert_eq!(
            output.name.as_deref(),
            Some("Vodafone Group Public Limited Company")
        );

        let draft = output.draft.expect("new LSE asset draft");
        assert_eq!(
            draft.name.as_deref(),
            Some("Vodafone Group Public Limited Company")
        );
        assert_eq!(draft.display_code.as_deref(), Some("VOD"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("VOD"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(draft.provider_config, None);
        assert_eq!(draft.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(draft.provider_symbol.as_deref(), Some("VOD.L"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_activity_currency_before_provider_quote() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "VOD.L",
                vec![yahoo_search_result(
                    "VOD.L",
                    "VOD",
                    "XLON",
                    "Vodafone Group Public Limited Company",
                    "GBp",
                    "VOD.L",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("VOD.L", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("VOD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(
            output.quote_ccy_source,
            Some(QuoteCcyResolutionSource::ExplicitInput)
        );

        let draft = output.draft.expect("new LSE asset draft");
        assert_eq!(draft.quote_ccy, "USD");
        assert_eq!(draft.provider_symbol.as_deref(), Some("VOD.L"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_activity_currency_before_mic_without_provider_quote(
    ) {
        let mut vod = yahoo_search_result(
            "VOD.L",
            "VOD",
            "XLON",
            "Vodafone Group Public Limited Company",
            "GBp",
            "VOD.L",
        );
        vod.currency = None;
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("VOD.L", vec![vod]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("VOD.L", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("VOD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(
            output.quote_ccy_source,
            Some(QuoteCcyResolutionSource::ExplicitInput)
        );

        let draft = output.draft.expect("new LSE asset draft");
        assert_eq!(draft.quote_ccy, "USD");
        assert_eq!(draft.provider_symbol.as_deref(), Some("VOD.L"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_keeps_provider_quote_unit_for_activity_major() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "VOD.L",
                vec![yahoo_search_result(
                    "VOD.L",
                    "VOD",
                    "XLON",
                    "Vodafone Group Public Limited Company",
                    "GBp",
                    "VOD.L",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("VOD.L", "GBP")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("VOD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XLON"));
        assert_eq!(output.quote_ccy.as_deref(), Some("GBp"));
        assert_eq!(
            output.quote_ccy_source,
            Some(QuoteCcyResolutionSource::ProviderQuote)
        );

        let draft = output.draft.expect("new LSE asset draft");
        assert_eq!(draft.quote_ccy, "GBp");
        assert_eq!(draft.provider_symbol.as_deref(), Some("VOD.L"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_provider_when_activity_currency_is_missing() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "VOD.L",
                vec![yahoo_search_result(
                    "VOD.L",
                    "VOD",
                    "XLON",
                    "Vodafone Group Public Limited Company",
                    "GBp",
                    "VOD.L",
                )],
            ),
        );
        let mut input = import_input("VOD.L", "USD");
        input.activity_currency = None;

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.quote_ccy.as_deref(), Some("GBp"));
        assert_eq!(
            output.quote_ccy_source,
            Some(QuoteCcyResolutionSource::ProviderQuote)
        );
    }

    #[tokio::test]
    async fn resolution_keeps_a_share_class_the_venue_contradicts() {
        // A broker sending `ZAAA.F` on Cboe Canada means BMO's currency-hedged unit
        // class. `.F` is Yahoo's Frankfurt suffix, so stripping it resolved `ZAAA` —
        // the unhedged listing, a different fund quoting ~4% away. Observed live in 33
        // activity records on 2026-07-30. The venue we were handed is the evidence that
        // `.F` is not a venue.
        let service = test_asset_service(Vec::new(), TestQuoteService::default());
        let mut input = import_input("ZAAA.F", "CAD");
        input.exchange_mic = Some("NEOE".to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("ZAAA.F"));
        assert_eq!(output.exchange_mic.as_deref(), Some("NEOE"));
        let draft = output.draft.expect("draft for an unseen instrument");
        assert_eq!(draft.instrument_symbol.as_deref(), Some("ZAAA.F"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("NEOE"));
    }

    #[tokio::test]
    async fn resolution_still_strips_a_suffix_the_venue_agrees_with() {
        // The ordinary case, unchanged: the venue and the suffix say the same thing.
        let service = test_asset_service(Vec::new(), TestQuoteService::default());
        let mut input = import_input("SHOP.TO", "CAD");
        input.exchange_mic = Some("XTSE".to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XTSE"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_preserves_share_class_identity() {
        let mut wrong_display_match = yahoo_search_result(
            "BRK.B",
            "BRK.B",
            "XASE",
            "YieldMax BRK.B Option Income Strategy ETF",
            "USD",
            "BRK.B",
        );
        wrong_display_match.score = 10_000.0;
        let mut berkshire = yahoo_search_result(
            "BRK.B",
            "BRK.B",
            "XNYS",
            "Berkshire Hathaway Inc.",
            "USD",
            "BRK-B",
        );
        berkshire.score = 1.0;
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("BRK.B", vec![wrong_display_match, berkshire]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("BRK.B", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("BRK.B"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.provider_symbol.as_deref(), Some("BRK-B"));
        assert_eq!(output.review_symbol.as_deref(), Some("BRK.B"));
        assert_eq!(output.name.as_deref(), Some("Berkshire Hathaway Inc."));

        let draft = output.draft.expect("new share-class draft");
        assert_eq!(draft.display_code.as_deref(), Some("BRK.B"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("BRK.B"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(draft.provider_config, None);
        assert_eq!(draft.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(draft.provider_symbol.as_deref(), Some("BRK-B"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_preserves_exchange_suffix_for_listed_etc() {
        let mut search_result =
            yahoo_search_result("4GLD.DE", "4GLD", "XETR", "Xetra-Gold", "EUR", "4GLD.DE");
        search_result.quote_type = "COMMODITY".to_string();
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("4GLD.DE", vec![search_result]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("4GLD.DE", "EUR")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("4GLD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(output.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(output.provider_symbol.as_deref(), Some("4GLD.DE"));
        assert_eq!(output.review_symbol.as_deref(), Some("4GLD.DE"));

        let draft = output.draft.expect("new listed ETC draft");
        assert_eq!(draft.display_code.as_deref(), Some("4GLD"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("4GLD"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(draft.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(draft.provider_config, None);
        assert_eq!(draft.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(draft.provider_symbol.as_deref(), Some("4GLD.DE"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_does_not_classify_invalid_provider_symbol_as_metal() {
        let quote_service = TestQuoteService::default();
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(Vec::new(), quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("WSLV.DE", "EUR")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["WSLV.DE"]);
        assert_eq!(output.canonical_symbol.as_deref(), Some("WSLV"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(output.quote_ccy.as_deref(), Some("EUR"));
        assert_eq!(output.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(output.review_symbol.as_deref(), Some("WSLV.DE"));
        assert_eq!(output.provider_symbol, None);
        assert_eq!(output.provider_config, None);

        let draft = output
            .draft
            .expect("unmatched invalid provider symbol draft");
        assert_eq!(draft.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("WSLV"));
        assert_eq!(draft.instrument_exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(draft.provider_config, None);
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_suffix_mic_beats_wrong_provider_result_order() {
        let mut wrong_mic =
            yahoo_search_result("APC", "APC", "XNAS", "ARKO Petroleum Corp.", "USD", "APC");
        wrong_mic.score = 10_000.0;
        let mut correct_mic =
            yahoo_search_result("APC.DE", "APC", "XETR", "Apple Inc.", "EUR", "APC.DE");
        correct_mic.score = 1.0;
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("APC.DE", vec![wrong_mic, correct_mic]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("APC.DE", "EUR")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.name.as_deref(), Some("Apple Inc."));
        assert_eq!(output.canonical_symbol.as_deref(), Some("APC"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XETR"));
        assert_eq!(output.quote_ccy.as_deref(), Some("EUR"));
        assert_eq!(output.provider_symbol.as_deref(), Some("APC.DE"));
        assert_eq!(output.review_symbol.as_deref(), Some("APC.DE"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_prefers_listed_fund_to_amfi_scheme() {
        // With AMFI enabled, an ISIN search lists Yahoo's BSE fund and AMFI's
        // scheme. The listed fund keeps winning, as before AMFI searched.
        let mut listed = yahoo_search_result(
            "0P0000YWL1.BO",
            "0P0000YWL1",
            "XBOM",
            "Parag Parikh Flexi Cap Dir Gr",
            "INR",
            "0P0000YWL1.BO",
        );
        listed.quote_type = "MUTUALFUND".to_string();
        let scheme = amfi_search_result(
            "122639",
            "Parag Parikh Flexi Cap Fund - Direct Plan - Growth",
        );
        // The registry lists AMFI's exact match first; order must not decide.
        for results in [
            vec![scheme.clone(), listed.clone()],
            vec![listed.clone(), scheme.clone()],
        ] {
            let service = test_asset_service(
                Vec::new(),
                TestQuoteService::default().with_result("INF879O01027", results),
            );

            let output = service
                .resolve_import_asset_inputs(vec![import_input("INF879O01027", "INR")])
                .await
                .unwrap()
                .pop()
                .unwrap();

            assert_eq!(output.provider_id.as_deref(), Some("YAHOO"));
            assert_eq!(output.provider_symbol.as_deref(), Some("0P0000YWL1.BO"));
            assert_eq!(output.exchange_mic.as_deref(), Some("XBOM"));
            assert!(!output.resolves_without_exchange);
        }
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_amfi_scheme_when_no_listing_matches() {
        let name = "Parag Parikh Flexi Cap Fund - Direct Plan - Growth";
        // OpenFIGI's text search answers a scheme code with unrelated bonds
        // that share the number; they sit on both sides of AMFI's scheme.
        let bond = SymbolSearchResult {
            provider_id: Some("OPENFIGI".to_string()),
            data_source: Some("OPENFIGI".to_string()),
            exchange: "EUWAX STUTTGART".to_string(),
            quote_type: "BOND".to_string(),
            currency: None,
            currency_source: None,
            long_name: "DEUTSCHE BANK AG - DB 0 01/21/13 000A".to_string(),
            ..amfi_search_result("122639", "")
        };
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default()
                .with_result("INF879O01027", vec![amfi_search_result("122639", name)])
                .with_result(
                    "122639",
                    vec![bond.clone(), amfi_search_result("122639", name), bond],
                ),
        );

        for symbol in ["INF879O01027", "122639"] {
            let output = service
                .resolve_import_asset_inputs(vec![import_input(symbol, "INR")])
                .await
                .unwrap()
                .pop()
                .unwrap();

            assert_eq!(output.provider_id.as_deref(), Some("AMFI"), "{symbol}");
            assert_eq!(
                output.canonical_symbol.as_deref(),
                Some("122639"),
                "{symbol}"
            );
            assert_eq!(output.exchange_mic, None, "{symbol}");
            assert!(output.resolves_without_exchange, "{symbol}");
            assert_eq!(output.quote_ccy.as_deref(), Some("INR"), "{symbol}");
            assert_eq!(output.name.as_deref(), Some(name), "{symbol}");
            let draft = output.draft.expect("new fund draft");
            assert_eq!(draft.instrument_symbol.as_deref(), Some("122639"));
            assert_eq!(
                draft.provider_config,
                Some(serde_json::json!({ "preferred_provider": "AMFI" })),
                "{symbol}"
            );
        }
    }

    /// #2461: only a provider that resolves the new asset from its own
    /// identifier, without a venue, lets it skip the exchange. A bare ticker
    /// for a generic provider, a symbol the named provider can't resolve, or a
    /// manually priced asset doesn't qualify.
    #[tokio::test]
    async fn test_resolve_import_asset_inputs_resolves_without_exchange_only_by_identifier() {
        let service = test_asset_service(Vec::new(), TestQuoteService::default());
        let input =
            |symbol: &str, provider: &str, quote_mode: Option<QuoteMode>| AssetResolutionInput {
                instrument_type: Some(InstrumentType::Equity),
                quote_mode,
                provider_id: Some(provider.to_string()),
                ..import_input(symbol, "INR")
            };

        for (input, expected) in [
            (input("118989", "AMFI", None), true),
            (input("UNLISTED", "AMFI", None), false),
            (input("UNLISTED", "YAHOO", None), false),
            (input("UNLISTED", "MOEX", None), false),
            (input("UNLISTED", "BOERSE_FRANKFURT", None), false),
            (input("UNLISTED", "CUSTOM_SCRAPER", None), false),
            (input("118989", "AMFI", Some(QuoteMode::Manual)), false),
        ] {
            let key = format!(
                "{} {:?} {:?}",
                input.source_symbol, input.provider_id, input.quote_mode
            );
            let output = service
                .resolve_import_asset_inputs(vec![input])
                .await
                .unwrap()
                .pop()
                .unwrap();

            assert_eq!(output.exchange_mic, None, "{key}");
            assert_eq!(output.resolves_without_exchange, expected, "{key}");
        }
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_crypto_pair_rejects_incompatible_equity_result() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "BTC-USD",
                vec![yahoo_search_result(
                    "0P0001P539",
                    "0P0001P539",
                    "OTCM",
                    "Franklin Templeton SinoAm Btchlg -USD",
                    "USD",
                    "0P0001P539",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("BTC-USD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("BTC"));
        assert_eq!(output.exchange_mic, None);
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.instrument_type, Some(InstrumentType::Crypto));
        assert_eq!(output.provider_symbol, None);
        assert_eq!(output.review_symbol.as_deref(), Some("BTC"));

        let draft = output.draft.expect("new crypto draft");
        assert_eq!(draft.display_code.as_deref(), Some("BTC"));
        assert_eq!(draft.instrument_symbol.as_deref(), Some("BTC"));
        assert_eq!(draft.instrument_exchange_mic, None);
        assert_eq!(draft.instrument_type, Some(InstrumentType::Crypto));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_crypto_pair_prefers_crypto_over_high_score_equity() {
        let mut bad_equity = yahoo_search_result(
            "0P0001P539",
            "0P0001P539",
            "OTCM",
            "Franklin Templeton SinoAm Btchlg -USD",
            "USD",
            "0P0001P539",
        );
        bad_equity.score = 10_000.0;
        let mut crypto_result =
            yahoo_search_result("BTC-USD", "BTC", "", "Bitcoin USD", "USD", "BTC-USD");
        crypto_result.quote_type = "CRYPTOCURRENCY".to_string();
        crypto_result.type_display = "Crypto".to_string();
        crypto_result.exchange_mic = None;
        crypto_result.canonical_exchange_mic = None;
        crypto_result.score = 1.0;

        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("BTC-USD", vec![bad_equity, crypto_result]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("BTC-USD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("BTC"));
        assert_eq!(output.exchange_mic, None);
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.instrument_type, Some(InstrumentType::Crypto));
        assert_eq!(output.provider_symbol.as_deref(), Some("BTC-USD"));
        assert_eq!(output.review_symbol.as_deref(), Some("BTC"));
        assert_eq!(output.provider_config, None);
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_exact_hyphenated_equity_can_override_weak_crypto_shape(
    ) {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "ABC-USD",
                vec![yahoo_search_result(
                    "ABC-USD",
                    "ABC-USD",
                    "XNYS",
                    "ABC USD Preference Shares",
                    "USD",
                    "ABC-USD",
                )],
            ),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("ABC-USD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("ABC-USD"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.instrument_type, Some(InstrumentType::Equity));
        assert_eq!(output.provider_symbol.as_deref(), Some("ABC-USD"));
        assert_eq!(output.review_symbol.as_deref(), Some("ABC-USD"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_currency_suffix_for_unsuffixed_symbol() {
        let tsx = yahoo_search_result("SHOP.TO", "SHOP", "XTSE", "Shopify Inc.", "CAD", "SHOP.TO");
        let quote_service = TestQuoteService::default()
            .with_result("SHOP.TO", vec![tsx])
            .with_result(
                "SHOP",
                vec![yahoo_search_result(
                    "SHOP",
                    "SHOP",
                    "XNYS",
                    "Shopify Inc.",
                    "USD",
                    "SHOP",
                )],
            );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(Vec::new(), quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("SHOP", "CAD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["SHOP.TO"]);
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XTSE"));
        assert_eq!(output.quote_ccy.as_deref(), Some("CAD"));
        assert_eq!(output.provider_symbol.as_deref(), Some("SHOP.TO"));
        assert_eq!(output.review_symbol.as_deref(), Some("SHOP.TO"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_falls_back_to_raw_unsuffixed_symbol() {
        let nyse = yahoo_search_result("SHOP", "SHOP", "XNYS", "Shopify Inc.", "USD", "SHOP");
        let quote_service = TestQuoteService::default().with_result("SHOP", vec![nyse]);
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(Vec::new(), quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("SHOP", "CAD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["SHOP.TO", "SHOP"]);
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.provider_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.review_symbol.as_deref(), Some("SHOP"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_searches_provider_for_isin_only_input() {
        let isin = "US0378331005";
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                isin,
                vec![yahoo_search_result(
                    "AAPL",
                    "AAPL",
                    "XNAS",
                    "Apple Inc.",
                    "USD",
                    "AAPL",
                )],
            ),
        );
        let mut input = import_input("", "USD");
        input.key = "isin-only".to_string();
        input.isin = Some(isin.to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.source_symbol, "");
        assert_eq!(output.canonical_symbol.as_deref(), Some("AAPL"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNAS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.provider_symbol.as_deref(), Some("AAPL"));
        assert!(output.draft.is_some());
    }

    /// #2419: a fund that no provider finds keeps the name from the import file,
    /// while a provider's name still wins over it.
    #[tokio::test]
    async fn test_resolve_import_asset_inputs_names_unmatched_asset_from_input() {
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result(
                "US0378331005",
                vec![yahoo_search_result(
                    "AAPL",
                    "AAPL",
                    "XNAS",
                    "Apple Inc.",
                    "USD",
                    "AAPL",
                )],
            ),
        );
        let mut unmatched = import_input("INF879O01027", "INR");
        unmatched.key = "unmatched".to_string();
        unmatched.name = Some(" PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN ".to_string());
        let mut matched = import_input("US0378331005", "USD");
        matched.key = "matched".to_string();
        matched.name = Some("APPLE FROM THE FILE".to_string());

        let outputs = service
            .resolve_import_asset_inputs(vec![unmatched, matched])
            .await
            .unwrap();

        let unmatched = &outputs[0];
        assert_eq!(
            unmatched.name.as_deref(),
            Some("PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN")
        );
        assert_eq!(
            unmatched
                .draft
                .as_ref()
                .and_then(|draft| draft.name.as_deref()),
            Some("PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN")
        );
        assert_eq!(outputs[1].name.as_deref(), Some("Apple Inc."));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_score_after_identity_constraints() {
        let mut lower_score =
            yahoo_search_result("ACME-A", "ACME", "XNYS", "Acme A", "USD", "ACME-A");
        lower_score.score = 1.0;
        let mut higher_score =
            yahoo_search_result("ACME-B", "ACME", "XNYS", "Acme B", "USD", "ACME-B");
        higher_score.score = 10_000.0;
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("ACME", vec![lower_score, higher_score]),
        );

        let output = service
            .resolve_import_asset_inputs(vec![import_input("ACME", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("ACME"));
        assert_eq!(output.name.as_deref(), Some("Acme B"));
        assert_eq!(output.provider_symbol.as_deref(), Some("ACME-B"));
    }

    /// #2405: the symbol search also returns substring hits on symbols and
    /// names, existing holdings first. A row for "A" must not take one of them.
    #[tokio::test]
    async fn test_resolve_import_asset_inputs_ignores_substring_search_hits() {
        let mut holding = yahoo_search_result(
            "RELIANCE.NS",
            "RELIANCE",
            "XNSE",
            "Reliance Industries",
            "INR",
            "RELIANCE.NS",
        );
        holding.is_existing = true;
        holding.existing_asset_id = Some("reliance".to_string());
        let quote_service = TestQuoteService::default()
            .with_result("A.NS", vec![holding.clone()])
            .with_result("A", vec![holding]);
        let service = test_asset_service(Vec::new(), quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("A", "INR")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.canonical_symbol.as_deref(), Some("A"));
        assert_eq!(output.existing_asset_id, None);
        assert_eq!(output.provider_symbol, None);
        assert_ne!(output.name.as_deref(), Some("Reliance Industries"));
    }

    /// HYDR is RusHydro on MOEX and a hydrogen ETF on Nasdaq. With both
    /// listings in the search results, the activity currency picks the venue.
    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_currency_to_pick_moex_listing() {
        let mut nasdaq = yahoo_search_result(
            "HYDR",
            "HYDR",
            "XNAS",
            "Global X Hydrogen ETF",
            "USD",
            "HYDR",
        );
        nasdaq.quote_type = "ETF".to_string();
        nasdaq.score = 20_000.0;
        let mut moex = yahoo_search_result("HYDR", "HYDR", "MISX", "RusHydro", "RUB", "HYDR");
        moex.provider_id = Some("MOEX".to_string());
        moex.data_source = Some("MOEX".to_string());
        moex.score = 0.0;
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("HYDR", vec![nasdaq, moex]),
        );

        let resolved = |currency: &'static str| {
            let service = &service;
            async move {
                service
                    .resolve_import_asset_inputs(vec![import_input("HYDR", currency)])
                    .await
                    .unwrap()
                    .pop()
                    .unwrap()
            }
        };

        let rub = resolved("RUB").await;
        assert_eq!(rub.exchange_mic.as_deref(), Some("MISX"));
        assert_eq!(rub.name.as_deref(), Some("RusHydro"));
        let usd = resolved("USD").await;
        assert_eq!(usd.exchange_mic.as_deref(), Some("XNAS"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_existing_isin_returns_canonical_identity() {
        let existing = Asset {
            id: "shop-nyse".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XNYS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "USD".to_string(),
            kind: AssetKind::Investment,
            metadata: Some(serde_json::json!({
                "identifiers": {
                    "isin": "CA82509L1076"
                }
            })),
            ..Default::default()
        };
        let service = test_asset_service(vec![existing], TestQuoteService::default());
        let mut input = import_input("SHOP", "USD");
        input.isin = Some("ca82509l1076".to_string());

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(output.existing_asset_id.as_deref(), Some("shop-nyse"));
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.name.as_deref(), Some("Shopify Inc."));
        assert!(output.draft.is_none());
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_existing_asset_before_provider() {
        let existing = Asset {
            id: "shop-tsx".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XTSE".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "CAD".to_string(),
            kind: AssetKind::Investment,
            provider_config: Some(serde_json::json!({ "preferred_provider": "YAHOO" })),
            ..Default::default()
        };
        let quote_service = TestQuoteService::default().with_result(
            "SHOP.TO",
            vec![yahoo_search_result(
                "SHOP.TO",
                "SHOP",
                "XTSE",
                "Shopify Inc.",
                "CAD",
                "SHOP.TO",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![existing], quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("SHOP.TO", "CAD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert!(search_calls.lock().unwrap().is_empty());
        assert_eq!(output.existing_asset_id.as_deref(), Some("shop-tsx"));
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XTSE"));
        assert_eq!(output.quote_ccy.as_deref(), Some("CAD"));
        assert_eq!(output.review_symbol.as_deref(), Some("SHOP.TO"));
        assert!(output.draft.is_none());
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_uses_existing_provider_alias_before_provider() {
        let existing = Asset {
            id: "acme-us".to_string(),
            name: Some("Acme Corporation".to_string()),
            display_code: Some("ACME".to_string()),
            instrument_symbol: Some("ACME".to_string()),
            instrument_exchange_mic: Some("XNYS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "USD".to_string(),
            kind: AssetKind::Investment,
            provider_config: Some(serde_json::json!({
                "preferred_provider": "YAHOO",
                "overrides": {
                    "YAHOO": { "type": "equity_symbol", "symbol": "ACME-OLD" }
                }
            })),
            ..Default::default()
        };
        let quote_service = TestQuoteService::default().with_result(
            "ACME-OLD",
            vec![yahoo_search_result(
                "ACME-OLD",
                "ACME-OLD",
                "XNYS",
                "Wrong provider fallback",
                "USD",
                "ACME-OLD",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![existing], quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("ACME-OLD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert!(search_calls.lock().unwrap().is_empty());
        assert_eq!(output.existing_asset_id.as_deref(), Some("acme-us"));
        assert_eq!(output.canonical_symbol.as_deref(), Some("ACME"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert!(output.draft.is_none());
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_never_matches_an_fx_pair_by_provider_symbol() {
        // A BTC/USD exchange rate fetched from Yahoo as BTC-USD (the symbol a
        // user maps by hand) shares that symbol with the coin itself.
        let btc_usd_rate = Asset {
            id: "fx-btc-usd".to_string(),
            name: Some("BTC/USD Exchange Rate".to_string()),
            display_code: Some("BTC/USD".to_string()),
            instrument_symbol: Some("BTC".to_string()),
            instrument_type: Some(InstrumentType::Fx),
            instrument_key: Some("FX:BTC/USD".to_string()),
            quote_ccy: "USD".to_string(),
            kind: AssetKind::Fx,
            provider_config: Some(serde_json::json!({
                "preferred_provider": "YAHOO",
                "overrides": {
                    "YAHOO": { "type": "fx_symbol", "symbol": "BTC-USD" }
                }
            })),
            ..Default::default()
        };
        let service = test_asset_service(vec![btc_usd_rate], TestQuoteService::default());

        let output = service
            .resolve_import_asset_inputs(vec![import_input("BTC-USD", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_ne!(output.existing_asset_id.as_deref(), Some("fx-btc-usd"));
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_local_quote_disambiguates_unqualified_symbol() {
        let shop_nyse = Asset {
            id: "shop-nyse".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XNYS".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "USD".to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        };
        let shop_tsx = Asset {
            id: "shop-tsx".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XTSE".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "CAD".to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        };
        let quote_service = TestQuoteService::default().with_result(
            "SHOP",
            vec![yahoo_search_result(
                "SHOP.TO",
                "SHOP",
                "XTSE",
                "Shopify Inc.",
                "CAD",
                "SHOP.TO",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![shop_nyse, shop_tsx], quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("SHOP", "CAD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert!(search_calls.lock().unwrap().is_empty());
        assert_eq!(output.existing_asset_id.as_deref(), Some("shop-tsx"));
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XTSE"));
        assert_eq!(output.quote_ccy.as_deref(), Some("CAD"));
        assert!(output.draft.is_none());
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_unqualified_symbol_does_not_match_cross_listing_by_symbol_only(
    ) {
        let shop_tsx = Asset {
            id: "shop-tsx".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XTSE".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "CAD".to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        };
        let quote_service = TestQuoteService::default().with_result(
            "SHOP",
            vec![yahoo_search_result(
                "SHOP",
                "SHOP",
                "XNYS",
                "Shopify Inc.",
                "USD",
                "SHOP",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![shop_tsx], quote_service);

        let output = service
            .resolve_import_asset_inputs(vec![import_input("SHOP", "USD")])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["SHOP"]);
        assert_eq!(output.existing_asset_id, None);
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.review_symbol.as_deref(), Some("SHOP"));
        assert!(output.draft.is_some());
    }

    #[tokio::test]
    async fn test_resolve_import_asset_inputs_missing_activity_currency_uses_account_currency_to_avoid_cross_listing_match(
    ) {
        let shop_tsx = Asset {
            id: "shop-tsx".to_string(),
            name: Some("Shopify Inc.".to_string()),
            display_code: Some("SHOP".to_string()),
            instrument_symbol: Some("SHOP".to_string()),
            instrument_exchange_mic: Some("XTSE".to_string()),
            instrument_type: Some(InstrumentType::Equity),
            quote_ccy: "CAD".to_string(),
            kind: AssetKind::Investment,
            ..Default::default()
        };
        let quote_service = TestQuoteService::default().with_result(
            "SHOP",
            vec![yahoo_search_result(
                "SHOP",
                "SHOP",
                "XNYS",
                "Shopify Inc.",
                "USD",
                "SHOP",
            )],
        );
        let search_calls = Arc::clone(&quote_service.search_calls);
        let service = test_asset_service(vec![shop_tsx], quote_service);
        let mut input = import_input("SHOP", "USD");
        input.activity_currency = None;

        let output = service
            .resolve_import_asset_inputs(vec![input])
            .await
            .unwrap()
            .pop()
            .unwrap();

        assert_eq!(search_calls.lock().unwrap().as_slice(), ["SHOP"]);
        assert_eq!(output.existing_asset_id, None);
        assert_eq!(output.canonical_symbol.as_deref(), Some("SHOP"));
        assert_eq!(output.exchange_mic.as_deref(), Some("XNYS"));
        assert_eq!(output.quote_ccy.as_deref(), Some("USD"));
        assert_eq!(output.provider_symbol.as_deref(), Some("SHOP"));
        assert!(output.draft.is_some());
    }

    #[test]
    fn test_import_asset_review_symbol_branches() {
        assert_eq!(
            AssetService::import_asset_review_symbol(
                "",
                Some("XETR"),
                Some(&InstrumentType::Equity)
            ),
            None
        );
        assert_eq!(
            AssetService::import_asset_review_symbol(
                "SHOP",
                Some("XTSE"),
                Some(&InstrumentType::Equity)
            )
            .as_deref(),
            Some("SHOP.TO")
        );
        assert_eq!(
            AssetService::import_asset_review_symbol(
                "XAU",
                Some("XMIL"),
                Some(&InstrumentType::Metal)
            )
            .as_deref(),
            Some("XAU")
        );
        assert_eq!(
            AssetService::import_asset_review_symbol("BTC", None, Some(&InstrumentType::Crypto))
                .as_deref(),
            Some("BTC")
        );
        assert_eq!(
            AssetService::import_asset_review_symbol("EURUSD=X", None, Some(&InstrumentType::Fx))
                .as_deref(),
            Some("EURUSD=X")
        );
        assert_eq!(
            AssetService::import_asset_review_symbol(
                "US0378331005",
                Some("XNAS"),
                Some(&InstrumentType::Equity)
            )
            .as_deref(),
            Some("US0378331005")
        );
        assert_eq!(
            AssetService::import_asset_review_symbol(
                "ACME",
                Some("UNKNOWN"),
                Some(&InstrumentType::Equity)
            )
            .as_deref(),
            Some("ACME")
        );
    }

    #[test]
    fn test_provider_config_for_resolution_only_stores_required_overrides() {
        let deterministic = AssetService::provider_config_for_resolution(
            Some("YAHOO"),
            Some("SHOP.TO"),
            Some(&InstrumentType::Equity),
            Some("SHOP"),
            Some("XTSE"),
            Some("CAD"),
        );
        assert_eq!(deterministic, None);

        let share_class = AssetService::provider_config_for_resolution(
            Some("YAHOO"),
            Some("BRK-B"),
            Some(&InstrumentType::Equity),
            Some("BRK.B"),
            None,
            Some("USD"),
        );
        assert_eq!(share_class, None);

        let equity_override = AssetService::provider_config_for_resolution(
            Some("YAHOO"),
            Some("SHOP.TSX"),
            Some(&InstrumentType::Equity),
            Some("SHOP"),
            Some("XTSE"),
            Some("CAD"),
        )
        .unwrap();
        assert_eq!(
            equity_override.get("overrides"),
            Some(&serde_json::json!({
                "YAHOO": {
                    "type": "equity_symbol",
                    "symbol": "SHOP.TSX"
                }
            }))
        );

        let metal_override = AssetService::provider_config_for_resolution(
            Some("METAL_PRICE_API"),
            Some("XAU-1KG"),
            Some(&InstrumentType::Metal),
            Some("XAU"),
            None,
            Some("USD"),
        )
        .unwrap();
        assert_eq!(
            metal_override.get("overrides"),
            Some(&serde_json::json!({
                "METAL_PRICE_API": {
                    "type": "metal_symbol",
                    "symbol": "XAU-1KG",
                    "quote": "USD"
                }
            }))
        );

        let missing_crypto_quote = AssetService::provider_config_for_resolution(
            Some("YAHOO"),
            Some("BTC-USD"),
            Some(&InstrumentType::Crypto),
            Some("BTC"),
            None,
            None,
        );
        assert_eq!(missing_crypto_quote, None);

        assert_eq!(
            AssetService::provider_config_for_resolution(
                None,
                Some("SHOP.TO"),
                Some(&InstrumentType::Equity),
                Some("SHOP"),
                Some("XTSE"),
                Some("CAD"),
            ),
            None
        );
    }

    #[test]
    fn test_refresh_market_quote_ccy_on_mic_change_when_quote_not_explicit() {
        assert!(AssetService::should_refresh_market_quote_ccy_on_mic_change(
            QuoteMode::Market,
            None,
            Some("xlon"),
            Some("XNAS"),
        ));
    }

    #[test]
    fn test_do_not_refresh_market_quote_ccy_without_mic_change() {
        assert!(
            !AssetService::should_refresh_market_quote_ccy_on_mic_change(
                QuoteMode::Market,
                None,
                Some(" xnas "),
                Some("XNAS"),
            )
        );
    }

    #[test]
    fn test_do_not_refresh_market_quote_ccy_when_quote_explicitly_set() {
        assert!(
            !AssetService::should_refresh_market_quote_ccy_on_mic_change(
                QuoteMode::Market,
                Some("USD"),
                Some("XLON"),
                Some("XNAS"),
            )
        );
    }

    #[test]
    fn test_bond_provider_config_is_none() {
        let provider_config = AssetService::inferred_provider_config(
            QuoteMode::Market,
            Some(&InstrumentType::Bond),
            Some("US91282CFT32"),
            None,
        );

        assert!(provider_config.is_none());
    }

    #[test]
    fn test_equity_provider_config_is_not_defaulted_to_yahoo() {
        let provider_config = AssetService::inferred_provider_config(
            QuoteMode::Market,
            Some(&InstrumentType::Equity),
            Some("SHOP"),
            Some("XTSE"),
        );

        assert!(provider_config.is_none());
    }

    #[test]
    fn test_bf_isin_equity_prefers_boerse_frankfurt() {
        let provider_config = AssetService::inferred_provider_config(
            QuoteMode::Market,
            Some(&InstrumentType::Equity),
            Some("IE00BTJRMP35"),
            Some("XETR"),
        );

        assert_eq!(
            provider_config,
            Some(serde_json::json!({ "preferred_provider": "BOERSE_FRANKFURT" })),
            "ISIN-backed XETR/XFRA equities should prefer Boerse Frankfurt"
        );
    }

    #[test]
    fn test_moex_equity_prefers_moex() {
        let provider_config = AssetService::inferred_provider_config(
            QuoteMode::Market,
            Some(&InstrumentType::Equity),
            Some("AFLT"),
            Some("MISX"),
        );

        assert_eq!(
            provider_config,
            Some(serde_json::json!({ "preferred_provider": "MOEX" })),
            "MISX equities should prefer MOEX"
        );

        let manual = AssetService::inferred_provider_config(
            QuoteMode::Manual,
            Some(&InstrumentType::Equity),
            Some("AFLT"),
            Some("MISX"),
        );
        assert!(manual.is_none(), "manual assets keep no provider config");
    }

    #[test]
    fn test_profile_provider_change_resets_sync_state() {
        let before = Asset {
            provider_config: Some(serde_json::json!({ "preferred_provider": "YAHOO" })),
            ..test_market_asset()
        };
        let after = Asset {
            provider_config: Some(serde_json::json!({
                "preferred_provider": "BOERSE_FRANKFURT"
            })),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_bond_isin_metadata_change_resets_sync_state() {
        let before = Asset {
            instrument_type: Some(InstrumentType::Bond),
            metadata: Some(serde_json::json!({
                "identifiers": {
                    "isin": "US912797NQ65"
                }
            })),
            ..test_market_asset()
        };
        let after = Asset {
            metadata: Some(serde_json::json!({
                "identifiers": {
                    "isin": "IT0005415291"
                }
            })),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_notes_change_does_not_reset_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            notes: Some("Updated notes".to_string()),
            ..before.clone()
        };

        assert!(!AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    fn test_bond_asset(bond: serde_json::Value) -> Asset {
        Asset {
            instrument_type: Some(InstrumentType::Bond),
            instrument_symbol: Some("US912828XY12".to_string()),
            metadata: Some(serde_json::json!({ "bond": bond })),
            ..test_market_asset()
        }
    }

    #[test]
    fn test_bond_pricing_input_change_resets_sync_state() {
        let before = test_bond_asset(serde_json::json!({ "maturityDate": "2032-02-15" }));

        for after in [
            test_bond_asset(serde_json::json!({ "maturityDate": "2033-02-15" })),
            test_bond_asset(serde_json::json!({
                "maturityDate": "2032-02-15", "couponRate": 0.04375
            })),
            test_bond_asset(serde_json::json!({
                "maturityDate": "2032-02-15", "couponFrequency": "ANNUAL"
            })),
        ] {
            assert!(
                AssetService::should_reset_sync_state_after_profile_change(&before, &after),
                "editing a bond pricing input must re-resolve the provider binding"
            );
        }
    }

    #[test]
    fn test_bond_face_value_change_does_not_reset_sync_state() {
        let before = test_bond_asset(serde_json::json!({ "maturityDate": "2032-02-15" }));
        let after = test_bond_asset(serde_json::json!({
            "maturityDate": "2032-02-15", "faceValue": 100
        }));

        // faceValue cancels out of the calculated price, so it changes nothing.
        assert!(!AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_non_bond_metadata_change_does_not_reset_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            metadata: Some(serde_json::json!({ "contractMultiplier": 50 })),
            ..before.clone()
        };

        assert!(!AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_quote_mode_change_resets_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            quote_mode: QuoteMode::Manual,
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_quote_ccy_change_resets_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            quote_ccy: "EUR".to_string(),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_instrument_type_change_resets_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            instrument_type: Some(InstrumentType::Bond),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_instrument_symbol_change_resets_sync_state() {
        let before = test_market_asset();
        let after = Asset {
            instrument_symbol: Some("MSFT".to_string()),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[test]
    fn test_instrument_exchange_mic_change_resets_sync_state() {
        let before = Asset {
            instrument_exchange_mic: Some("XNAS".to_string()),
            ..test_market_asset()
        };
        let after = Asset {
            instrument_exchange_mic: Some("XLON".to_string()),
            ..before.clone()
        };

        assert!(AssetService::should_reset_sync_state_after_profile_change(
            &before, &after
        ));
    }

    #[tokio::test]
    async fn bulk_enrichment_emits_one_event_for_all_multiplier_changes() {
        let option_a = Asset {
            id: "option-a".to_string(),
            instrument_symbol: Some("OPTION-A".to_string()),
            instrument_type: None,
            ..test_market_asset()
        };
        let option_b = Asset {
            id: "option-b".to_string(),
            instrument_symbol: Some("OPTION-B".to_string()),
            instrument_type: None,
            ..test_market_asset()
        };
        let equity = Asset {
            id: "equity".to_string(),
            instrument_symbol: Some("EQUITY".to_string()),
            ..test_market_asset()
        };
        let quote_service = TestQuoteService::default();
        for symbol in ["OPTION-A", "OPTION-B"] {
            quote_service.profiles.lock().unwrap().insert(
                symbol.to_string(),
                ProviderProfile {
                    symbol: symbol.to_string(),
                    asset_type: Some("OPTION".to_string()),
                    currency: "USD".to_string(),
                    data_source: "TEST".to_string(),
                    ..Default::default()
                },
            );
        }
        quote_service.profiles.lock().unwrap().insert(
            "EQUITY".to_string(),
            ProviderProfile {
                symbol: "EQUITY".to_string(),
                asset_type: Some("EQUITY".to_string()),
                currency: "USD".to_string(),
                data_source: "TEST".to_string(),
                ..Default::default()
            },
        );
        let event_sink = Arc::new(MockDomainEventSink::new());
        let service = AssetService::new(
            Arc::new(TestAssetRepository::with_assets(vec![
                option_a, option_b, equity,
            ])),
            Arc::new(quote_service),
        )
        .unwrap()
        .with_event_sink(event_sink.clone());

        assert_eq!(
            service
                .enrich_assets(vec![
                    "option-a".to_string(),
                    "equity".to_string(),
                    "option-b".to_string(),
                ])
                .await
                .unwrap(),
            (3, 0, 0),
        );

        let events = event_sink.events();
        assert_eq!(events.len(), 1);
        let DomainEvent::AssetsUpdated { asset_ids } = &events[0] else {
            panic!("expected one AssetsUpdated event");
        };
        assert_eq!(
            asset_ids,
            &vec!["option-a".to_string(), "option-b".to_string()]
        );
    }

    /// #2532: a USD-traded London ETF kept its quote currency until the first
    /// enrichment, which reported none and so took the exchange's GBp. The
    /// exchange still fixes the unit of a pence-quoted listing stored as GBP,
    /// while preserving GBp/GBX when the provider names no currency.
    #[tokio::test]
    async fn enrichment_keeps_a_listing_currency_other_than_the_exchanges() {
        let cases = [
            ("cspx", "CSPX", "USD", "YAHOO", "", "USD"),
            ("vod", "VOD", "GBP", "ALPHA_VANTAGE", "", "GBp"),
            ("lloy", "LLOY", "gbp", "YAHOO", "GBp", "GBp"),
            ("azn", "AZN", "GBP", "YAHOO", "GBp", "GBp"),
            ("vusa", "VUSA", "GBP", "YAHOO", "GBP", "GBP"),
            // Import saves London's pence; Yahoo says these trade in pounds.
            ("vuke", "VUKE", "GBp", "YAHOO", "GBP", "GBP"),
            ("vags", "VAGS", "GBX", "YAHOO", "GBP", "GBP"),
            ("barc", "BARC", "GBX", "YAHOO", "GBp", "GBp"),
            // Yahoo's search fallback names no currency: existing unit stays.
            ("vmid", "VMID", "GBP", "YAHOO", "", "GBP"),
            ("hsba", "HSBA", "GBX", "YAHOO", "", "GBX"),
            ("ulvr", "ULVR", "GBp", "YAHOO", "", "GBp"),
            // Non-Yahoo providers without a currency keep existing minor units.
            ("bp", "BP", "GBX", "ALPHA_VANTAGE", "", "GBX"),
            ("shel", "SHEL", "GBp", "ALPHA_VANTAGE", "", "GBp"),
            // Empty quote currency on XLON still takes the exchange default.
            ("tsco", "TSCO", "", "YAHOO", "", "GBp"),
        ];
        let repo = Arc::new(TestAssetRepository::with_assets(
            cases
                .iter()
                .map(|(id, symbol, quote_ccy, _, _, _)| Asset {
                    id: (*id).to_string(),
                    instrument_symbol: Some((*symbol).to_string()),
                    instrument_exchange_mic: Some("XLON".to_string()),
                    quote_ccy: (*quote_ccy).to_string(),
                    ..test_market_asset()
                })
                .collect(),
        ));
        let quotes = TestQuoteService::default();
        for (_, symbol, _, source, currency, _) in cases {
            quotes.profiles.lock().unwrap().insert(
                symbol.to_string(),
                ProviderProfile {
                    symbol: symbol.to_string(),
                    currency: currency.to_string(),
                    data_source: source.to_string(),
                    ..Default::default()
                },
            );
        }
        let service = AssetService::new(repo.clone(), Arc::new(quotes)).unwrap();

        for (id, _, _, _, _, expected) in cases {
            service.enrich_asset_profile(id).await.unwrap();
            assert_eq!(repo.get_by_id(id).unwrap().quote_ccy, expected, "{id}");
        }
    }

    #[tokio::test]
    async fn enrichment_preserves_concurrent_quote_currency_edit() {
        let repo = Arc::new(TestAssetRepository::with_assets(vec![Asset {
            id: "vuke".to_string(),
            instrument_symbol: Some("VUKE".to_string()),
            instrument_exchange_mic: Some("XLON".to_string()),
            quote_ccy: "GBP".to_string(),
            ..test_market_asset()
        }]));
        let quotes = TestQuoteService::default();
        quotes.profiles.lock().unwrap().insert(
            "VUKE".to_string(),
            ProviderProfile {
                symbol: "VUKE".to_string(),
                currency: "GBP".to_string(),
                data_source: "YAHOO".to_string(),
                ..Default::default()
            },
        );
        *quotes.edit_quote_ccy_during_fetch.lock().unwrap() =
            Some((repo.clone(), "GBp".to_string()));
        let service = AssetService::new(repo.clone(), Arc::new(quotes)).unwrap();

        service.enrich_asset_profile("vuke").await.unwrap();
        assert_eq!(repo.get_by_id("vuke").unwrap().quote_ccy, "GBp");
    }

    /// #2265: a profile without a name (Yahoo has none for some funds, AMFI never
    /// sends one) keeps the name the user gave the asset.
    #[tokio::test]
    async fn enrichment_without_a_provider_name_keeps_the_stored_name() {
        let repo = Arc::new(TestAssetRepository::with_assets(vec![Asset {
            name: Some("WhiteOak Capital Fund Dir Gr".to_string()),
            instrument_symbol: Some("0P00036T6I".to_string()),
            instrument_exchange_mic: Some("XBOM".to_string()),
            instrument_type: None,
            quote_ccy: "INR".to_string(),
            ..test_market_asset()
        }]));
        let quotes = TestQuoteService::default();
        quotes.profiles.lock().unwrap().insert(
            "0P00036T6I".to_string(),
            ProviderProfile {
                symbol: "0P00036T6I".to_string(),
                asset_type: Some("MUTUALFUND".to_string()),
                data_source: "YAHOO".to_string(),
                ..Default::default()
            },
        );
        let service = AssetService::new(repo.clone(), Arc::new(quotes)).unwrap();

        service.enrich_asset_profile("asset-1").await.unwrap();

        let asset = repo.get_by_id("asset-1").unwrap();
        assert_eq!(asset.name.as_deref(), Some("WhiteOak Capital Fund Dir Gr"));
        assert!(asset.metadata.is_some(), "the profile was applied");
    }

    fn test_market_asset() -> Asset {
        Asset {
            id: "asset-1".to_string(),
            kind: AssetKind::Investment,
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("AAPL".to_string()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn test_delisted_moex_import_avoids_foreign_ticker_collision() {
        let foreign = yahoo_search_result(
            "600107.SS",
            "600107",
            "XSHG",
            "Mailyard",
            "CNY",
            "600107.SS",
        );
        let mut moex = yahoo_search_result("MAIL", "MAIL", "MISX", "VK GDR", "RUB", "MAIL");
        moex.provider_id = Some("MOEX".to_string());
        moex.data_source = Some("MOEX".to_string());
        let service = test_asset_service(
            Vec::new(),
            TestQuoteService::default().with_result("MAIL", vec![foreign, moex]),
        );
        let output = service
            .resolve_import_asset_inputs(vec![import_input("MAIL", "RUB")])
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(output.canonical_symbol.as_deref(), Some("MAIL"));
        assert_eq!(output.exchange_mic.as_deref(), Some("MISX"));
        assert_eq!(output.provider_id.as_deref(), Some("MOEX"));
    }

    #[tokio::test]
    async fn split_asset_merge_emits_scoped_rebuild_events() {
        let event_sink = Arc::new(MockDomainEventSink::new());
        let service = AssetService::new(
            Arc::new(TestAssetRepository::default()),
            Arc::new(TestQuoteService::default()),
        )
        .unwrap()
        .with_event_sink(event_sink.clone());

        let report = service.merge_split_asset("neoe", "xneo").await.unwrap();
        assert_eq!(report.activities_moved, 2);

        let events = event_sink.events();
        assert_eq!(events.len(), 3);
        let DomainEvent::ActivitiesChanged {
            account_ids,
            asset_ids,
            currencies,
            earliest_activity_at_utc,
        } = &events[0]
        else {
            panic!("expected ActivitiesChanged first, got {:?}", events[0]);
        };
        assert_eq!(account_ids, &vec!["acc1".to_string()]);
        assert_eq!(asset_ids, &vec!["neoe".to_string(), "xneo".to_string()]);
        assert_eq!(currencies, &vec!["CAD".to_string()]);
        assert!(
            earliest_activity_at_utc.is_none(),
            "a merge rebuilds the accounts in full"
        );
        assert!(matches!(
            &events[1],
            DomainEvent::AssetClassificationsChanged { asset_ids, taxonomy_ids }
                if asset_ids == &vec!["neoe".to_string()]
                    && taxonomy_ids == &vec!["instrument_type".to_string()]
        ));
        assert!(matches!(
            &events[2],
            DomainEvent::AssetsMerged { source_id, target_id, activities_migrated: 2 }
                if source_id == "xneo" && target_id == "neoe"
        ));
        assert!(!events
            .iter()
            .any(|event| matches!(event, DomainEvent::AssetsUpdated { .. })));
    }

    #[tokio::test]
    async fn split_asset_merge_runs_a_price_job_when_it_rebuilds_no_account() {
        let event_sink = Arc::new(MockDomainEventSink::new());
        let repository = TestAssetRepository {
            merge_report: Some(crate::assets::AssetMergeReport {
                survivor_id: "neoe".to_string(),
                duplicate_id: "xneo".to_string(),
                quotes_moved: 3,
                ..Default::default()
            }),
            ..Default::default()
        };
        let service =
            AssetService::new(Arc::new(repository), Arc::new(TestQuoteService::default()))
                .unwrap()
                .with_event_sink(event_sink.clone());

        service.merge_split_asset("neoe", "xneo").await.unwrap();

        // A holdings snapshot of the survivor reads the moved prices, and
        // nothing else would start the job that revalues it.
        let events = event_sink.events();
        assert!(
            matches!(
                &events[..],
                [
                    DomainEvent::PriceHistoryChanged,
                    DomainEvent::AssetsMerged { .. }
                ]
            ),
            "got {events:?}"
        );
    }
}
