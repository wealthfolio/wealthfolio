use crate::assets::{AssetKind, InstrumentType};
use crate::errors::Result;
use crate::fx::currency::{normalize_amount, normalize_currency_code};
use crate::fx::currency_converter::CurrencyConverter;
use crate::fx::FxServiceTrait;
use crate::portfolio::coordinator::replace_unusable_quotes;
use crate::portfolio::holdings::{Holding, HoldingType, MonetaryValue};
use crate::quotes::{LatestQuotePair, QuoteServiceTrait};
use crate::utils::time_utils::{parse_user_timezone_or_default, user_today};
use async_trait::async_trait;
use chrono::NaiveDate;
use log::{debug, warn};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[async_trait]
pub trait HoldingsValuationServiceTrait: Send + Sync {
    async fn calculate_holdings_live_valuation(&self, holdings: &mut [Holding]) -> Result<()>;
    async fn calculate_with_captured_fx(
        &self,
        holdings: &mut [Holding],
        _fx: Arc<CurrencyConverter>,
        _day: NaiveDate,
    ) -> Result<()> {
        self.calculate_holdings_live_valuation(holdings).await
    }
}

fn gain_pct_from_basis(amount: Option<Decimal>, basis: Option<Decimal>) -> Option<Decimal> {
    let (amount, basis) = amount.zip(basis)?;
    let exposure = basis.abs();
    if exposure > Decimal::ZERO {
        Some((amount / exposure).round_dp(4))
    } else if amount.is_zero() {
        Some(Decimal::ZERO)
    } else {
        None
    }
}

#[derive(Clone)]
pub struct HoldingsValuationService {
    fx_service: Arc<dyn FxServiceTrait>,
    quote_service: Arc<dyn QuoteServiceTrait>,
    timezone: Arc<RwLock<String>>,
    captured_fx: Option<(Arc<CurrencyConverter>, NaiveDate)>,
    #[cfg(test)]
    today_override: Option<NaiveDate>,
}

impl HoldingsValuationService {
    pub fn new(
        fx_service: Arc<dyn FxServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
    ) -> Self {
        Self::new_with_timezone(
            fx_service,
            quote_service,
            Arc::new(RwLock::new(String::new())),
        )
    }

    pub fn new_with_timezone(
        fx_service: Arc<dyn FxServiceTrait>,
        quote_service: Arc<dyn QuoteServiceTrait>,
        timezone: Arc<RwLock<String>>,
    ) -> Self {
        Self {
            fx_service,
            quote_service,
            timezone,
            captured_fx: None,
            #[cfg(test)]
            today_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_today(mut self, today: NaiveDate) -> Self {
        self.today_override = Some(today);
        self
    }

    fn today_in_user_timezone(&self) -> chrono::NaiveDate {
        #[cfg(test)]
        if let Some(today) = self.today_override {
            return today;
        }
        if let Some((_, day)) = &self.captured_fx {
            return *day;
        }
        let tz = parse_user_timezone_or_default(
            &self
                .timezone
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        user_today(tz)
    }

    fn get_fx_rate(
        &self,
        from_curr: &str,
        to_curr: &str,
        context_msg: &str,
        fx_cache: &mut HashMap<(String, String), Option<Decimal>>,
    ) -> Option<Decimal> {
        let cache_key = (from_curr.to_string(), to_curr.to_string());
        if let Some(rate) = fx_cache.get(&cache_key) {
            return *rate;
        }

        let lookup = match &self.captured_fx {
            Some((converter, day)) => {
                let (from_factor, from) = normalize_amount(Decimal::ONE, from_curr);
                let (to_factor, to) = normalize_amount(Decimal::ONE, to_curr);
                converter
                    .get_rate(from, to, *day)
                    .map(|rate| rate * from_factor / to_factor)
                    .map_err(crate::Error::from)
            }
            None => self.fx_service.get_latest_exchange_rate(from_curr, to_curr),
        };
        let rate = match lookup {
            Ok(rate) if rate > Decimal::ZERO => Some(rate),
            Ok(_) => None,
            Err(e) => {
                warn!(
                    "{}: Error getting FX rate {}->{}: {}.",
                    context_msg, from_curr, to_curr, e
                );
                None
            }
        };
        fx_cache.insert(cache_key, rate);
        rate
    }

    // Helper to fetch necessary market data in batches
    async fn fetch_batch_quote_data(
        &self,
        holdings: &[Holding],
    ) -> Result<HashMap<String, LatestQuotePair>> {
        // Use asset ID (not symbol) for quote lookups
        // Asset ID is the unique identifier matching quotes table (e.g., "SHOP:XTSE", "BTC:USD")
        let required_asset_ids: Vec<String> = holdings
            .iter()
            .filter(|holding| holding.quantity != Decimal::ZERO)
            .filter_map(|holding| {
                // Include both Security and AlternativeAsset holdings
                match holding.holding_type {
                    HoldingType::Security | HoldingType::AlternativeAsset => {
                        holding.instrument.as_ref().map(|inst| inst.id.clone())
                    }
                    HoldingType::Cash => None, // Skip cash holdings
                }
            })
            .collect();

        let mut latest_quote_pairs = if !required_asset_ids.is_empty() {
            self.quote_service
                .get_latest_quotes_pair(&required_asset_ids)?
        } else {
            HashMap::new()
        };

        // Securities only: zero can be an alternative asset's value (a loan
        // paid off).
        let security_ids: Vec<String> = holdings
            .iter()
            .filter(|holding| holding.holding_type == HoldingType::Security)
            .filter_map(|holding| holding.instrument.as_ref().map(|inst| inst.id.clone()))
            .collect();
        replace_unusable_quotes(
            &self.quote_service,
            &security_ids,
            None,
            &mut latest_quote_pairs,
        )
        .await?;

        Ok(latest_quote_pairs)
    }
}

#[async_trait]
impl HoldingsValuationServiceTrait for HoldingsValuationService {
    async fn calculate_with_captured_fx(
        &self,
        holdings: &mut [Holding],
        fx: Arc<CurrencyConverter>,
        day: NaiveDate,
    ) -> Result<()> {
        let mut valuation = self.clone();
        valuation.captured_fx = Some((fx, day));
        valuation.calculate_holdings_live_valuation(holdings).await
    }

    async fn calculate_holdings_live_valuation(&self, holdings: &mut [Holding]) -> Result<()> {
        if holdings.is_empty() {
            return Ok(());
        }
        debug!(
            "Starting calculate_holdings_live_valuation for {} holdings.",
            holdings.len()
        );

        // --- Fetch Batch Market Data ---
        let latest_quote_pairs: HashMap<String, LatestQuotePair> =
            self.fetch_batch_quote_data(holdings).await?;

        let today = self.today_in_user_timezone();
        let mut fx_cache: HashMap<(String, String), Option<Decimal>> = HashMap::new();

        for holding in holdings.iter_mut() {
            match holding.holding_type {
                HoldingType::Security => {
                    // Use asset ID for quote lookups (e.g., "SHOP:XTSE", not "SHOP")
                    if let Some(asset_id) = holding.instrument.as_ref().map(|i| i.id.clone()) {
                        holding.as_of_date = latest_quote_pairs
                            .get(&asset_id)
                            .map(|qp| qp.latest.timestamp.date_naive())
                            .unwrap_or(today);
                    } else {
                        holding.as_of_date = today;
                    }
                    let base_currency = holding.base_currency.clone();
                    self.calculate_security_valuation(
                        holding,
                        &base_currency,
                        &latest_quote_pairs,
                        &mut fx_cache,
                    )
                    .await?;
                }
                HoldingType::AlternativeAsset => {
                    // Use asset ID for quote lookups
                    if let Some(asset_id) = holding.instrument.as_ref().map(|i| i.id.clone()) {
                        holding.as_of_date = latest_quote_pairs
                            .get(&asset_id)
                            .map(|qp| qp.latest.timestamp.date_naive())
                            .unwrap_or(today);
                    } else {
                        holding.as_of_date = today;
                    }
                    let base_currency = holding.base_currency.clone();
                    self.calculate_alternative_asset_valuation(
                        holding,
                        &base_currency,
                        &latest_quote_pairs,
                        &mut fx_cache,
                    )
                    .await?;
                }
                HoldingType::Cash => {
                    holding.as_of_date = today;
                    let base_currency = holding.base_currency.clone();
                    self.calculate_cash_valuation(holding, &base_currency, &mut fx_cache)?;
                }
            }
        }

        debug!("Finished calculate_holdings_live_valuation.");
        Ok(())
    }
}

// --- New Helper Methods for Valuation ---

impl HoldingsValuationService {
    async fn calculate_security_valuation(
        &self,
        holding: &mut Holding,
        base_currency: &str,
        latest_quote_pairs: &HashMap<String, LatestQuotePair>,
        fx_cache: &mut HashMap<(String, String), Option<Decimal>>,
    ) -> Result<()> {
        let instrument = match &holding.instrument {
            Some(inst) => inst,
            None => {
                warn!(
                    "Skipping valuation for security holding {} without instrument.",
                    holding.id
                );
                return Ok(());
            }
        };
        let asset_id = &instrument.id; // Use ID for quote lookups
        let symbol = &instrument.symbol; // Use symbol for logging
        let quantity = holding.quantity;
        let pos_currency = &holding.local_currency;
        let normalized_position_currency = normalize_currency_code(pos_currency);
        let context_msg = format!("HoldingValuation [Security {} ({})]", symbol, asset_id);

        // --- Calculate FX Rate (Needed even for zero quantity) ---
        let fx_rate_local_to_base = self.get_fx_rate(
            pos_currency,
            base_currency,
            &format!("{}: FX Local->Base", context_msg),
            fx_cache,
        );
        holding.fx_rate = fx_rate_local_to_base;

        // --- Calculate Base Cost Basis (If applicable) ---
        if let Some(cost_basis) = &mut holding.cost_basis {
            if holding.translate_observed_basis && cost_basis.base.is_none() {
                cost_basis.base = cost_basis
                    .local
                    .zip(fx_rate_local_to_base)
                    .map(|(cost, rate)| cost * rate);
            }
        } else {
            warn!("{}: Cost basis local value missing...", context_msg);
        }

        // --- Handle Zero Quantity ---
        if quantity == Decimal::ZERO {
            holding.market_value = MonetaryValue::zero();
            holding.price = None;
            holding.unrealized_gain = None;
            holding.unrealized_gain_pct = None;
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
            // FX rate and base cost basis are already set above
            return Ok(());
        }

        // --- Handle Expired Options ---
        // Expired options are worth $0. Set market value to zero and realize the loss.
        let today = self.today_in_user_timezone();
        if is_expired_option(holding.metadata.as_ref(), today) {
            debug!(
                "{}: Option expired. Setting market value to zero.",
                context_msg
            );
            holding.price = Some(Decimal::ZERO);
            holding.market_value = MonetaryValue::zero();

            if let Some(cost_basis) = &holding.cost_basis {
                let neg_local = cost_basis.local.map(|cost| -cost);
                let neg_base = cost_basis.base.map(|cost| -cost);
                holding.unrealized_gain = Some(MonetaryValue {
                    local: neg_local,
                    base: neg_base,
                });
                holding.unrealized_gain_pct = gain_pct_from_basis(neg_local, cost_basis.local);
            } else {
                holding.unrealized_gain = None;
                holding.unrealized_gain_pct = None;
            }
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
            holding.realized_gain = None;
            holding.realized_gain_pct = None;
            holding.total_gain = holding.unrealized_gain.clone();
            holding.total_gain_pct = holding.unrealized_gain_pct;
            return Ok(());
        }

        // --- Fetch and Process Quote Data (For Non-Zero Quantity) ---
        if let Some(quote_pair) = latest_quote_pairs.get(asset_id) {
            let latest_quote = &quote_pair.latest;
            let prev_quote_opt = quote_pair.previous.as_ref();

            let (normalized_price, normalized_quote_currency) =
                normalize_amount(latest_quote.close, &latest_quote.currency);

            if normalized_position_currency != normalized_quote_currency {
                warn!(
                    "{}: Holding currency ({}) differs from quote currency ({}). Using quote currency FX for market value conversion.",
                    context_msg, pos_currency, latest_quote.currency
                );
            }

            let fx_rate_quote_to_base = self.get_fx_rate(
                normalized_quote_currency,
                base_currency,
                &format!("{}: FX Quote->Base", context_msg),
                fx_cache,
            );

            let market_value_quote_major =
                normalized_price * quantity * holding.contract_multiplier;

            let fx_rate_quote_to_local = self.get_fx_rate(
                normalized_quote_currency,
                pos_currency,
                &format!("{}: FX Quote->Local", context_msg),
                fx_cache,
            );
            let market_price_local = fx_rate_quote_to_local.map(|rate| normalized_price * rate);
            holding.price = market_price_local;

            let market_value_local =
                fx_rate_quote_to_local.map(|rate| market_value_quote_major * rate);
            let market_value_base =
                fx_rate_quote_to_base.map(|rate| market_value_quote_major * rate);

            holding.market_value = MonetaryValue {
                local: market_value_local,
                base: market_value_base,
            };

            if let Some(cost_basis) = &holding.cost_basis {
                let cost_basis_base = cost_basis.base;

                let unrealized_gain_local = market_value_local
                    .zip(cost_basis.local)
                    .map(|(value, cost)| value - cost);
                let unrealized_gain_base = market_value_base
                    .zip(cost_basis_base)
                    .map(|(value, cost)| value - cost);

                holding.unrealized_gain = Some(MonetaryValue {
                    local: unrealized_gain_local,
                    base: unrealized_gain_base,
                });

                holding.unrealized_gain_pct =
                    gain_pct_from_basis(unrealized_gain_local, cost_basis.local);
            } else {
                holding.unrealized_gain = None;
                holding.unrealized_gain_pct = None;
                warn!(
                    "{}: Cost basis missing. Cannot calculate unrealized gain.",
                    context_msg
                );
            }

            // A manual price only moves on the day it is entered. Market quotes
            // still compare the latest two exchange sessions across weekends.
            let quote_is_stale =
                instrument.pricing_mode != "MARKET" && latest_quote.timestamp.date_naive() != today;

            if quote_is_stale {
                holding.prev_close_value = Some(holding.market_value.clone());
                holding.day_change = Some(MonetaryValue::zero());
                holding.day_change_pct = Some(Decimal::ZERO);
            } else if let Some(prev_quote) = prev_quote_opt {
                let (prev_price_normalized, prev_quote_currency_normalized) =
                    normalize_amount(prev_quote.close, &prev_quote.currency);

                if prev_quote_currency_normalized == normalized_quote_currency {
                    let prev_value_quote_major =
                        prev_price_normalized * quantity * holding.contract_multiplier;

                    let fx_rate_prev_quote_to_local = fx_rate_quote_to_local;
                    let fx_rate_prev_quote_to_base = fx_rate_quote_to_base;

                    let prev_value_local =
                        fx_rate_prev_quote_to_local.map(|rate| prev_value_quote_major * rate);
                    let prev_value_base =
                        fx_rate_prev_quote_to_base.map(|rate| prev_value_quote_major * rate);

                    holding.prev_close_value = Some(MonetaryValue {
                        local: prev_value_local,
                        base: prev_value_base,
                    });

                    let day_change_quote_major = market_value_quote_major - prev_value_quote_major;
                    let day_change_local =
                        fx_rate_prev_quote_to_local.map(|rate| day_change_quote_major * rate);
                    let day_change_base =
                        fx_rate_prev_quote_to_base.map(|rate| day_change_quote_major * rate);

                    holding.day_change = Some(MonetaryValue {
                        local: day_change_local,
                        base: day_change_base,
                    });

                    let prev_exposure_base = prev_value_base.map(|value| value.abs());
                    if let Some(exposure) = prev_exposure_base.filter(|value| !value.is_zero()) {
                        holding.day_change_pct =
                            day_change_base.map(|value| (value / exposure).round_dp(4));
                    } else if day_change_base != Some(Decimal::ZERO) {
                        holding.day_change_pct = None;
                    } else {
                        holding.day_change_pct = Some(Decimal::ZERO);
                    }
                } else {
                    warn!(
                        "{}: Currency mismatch latest ({}) vs previous ({}) quote. Cannot calculate day gain.",
                        context_msg, normalized_quote_currency, prev_quote_currency_normalized
                    );
                    holding.day_change = None;
                    holding.day_change_pct = None;
                    holding.prev_close_value = None;
                }
            } else {
                warn!(
                    "{}: Missing previous day quote. Cannot calculate day gain.",
                    context_msg
                );
                holding.day_change = None;
                holding.day_change_pct = None;
                holding.prev_close_value = None;
            }
        } else {
            // No quote yet: the holding is worth its cost until a quote prices
            // it, as the account valuation and the engine value it
            // (architecture §4.5). Without a cost it stays unpriced, and so
            // does an option contract: its cost outlives its expiry.
            let is_option = instrument.instrument_type == Some(InstrumentType::Option);
            let cost_local = holding
                .cost_basis
                .as_ref()
                .and_then(|cost_basis| cost_basis.local)
                .filter(|cost| !cost.is_zero() && !is_option);
            holding.price = None;
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
            match cost_local {
                Some(cost_local) => {
                    debug!(
                        "{}: Quote pair data missing. Valued at its cost.",
                        context_msg
                    );
                    let value_base = fx_rate_local_to_base.map(|rate| cost_local * rate);
                    holding.market_value = MonetaryValue::new(cost_local, value_base);
                    let cost_base = holding
                        .cost_basis
                        .as_ref()
                        .and_then(|cost_basis| cost_basis.base);
                    holding.unrealized_gain = Some(MonetaryValue::new(
                        Decimal::ZERO,
                        value_base.zip(cost_base).map(|(value, cost)| value - cost),
                    ));
                    holding.unrealized_gain_pct = Some(Decimal::ZERO);
                }
                None => {
                    warn!(
                        "{}: Quote pair data missing. Market valuation incomplete.",
                        context_msg
                    );
                    holding.market_value = MonetaryValue::unavailable();
                    holding.unrealized_gain = None;
                    holding.unrealized_gain_pct = None;
                }
            }
        }

        holding.realized_gain = None;
        holding.realized_gain_pct = None;
        holding.total_gain = holding.unrealized_gain.clone();
        holding.total_gain_pct = holding.unrealized_gain_pct;

        Ok(())
    }

    /// Calculate valuation for alternative assets (Property, Vehicle, Collectible, PhysicalPrecious, Liability, Other).
    ///
    /// Key differences from security valuation:
    /// - Uses MANUAL data source quotes
    /// - Gain calculation uses purchase_price from metadata (if available) instead of lot-based cost basis
    /// - No day change calculation (manual valuations don't have daily updates)
    /// - Property: quantity = ownership fraction, quote.close = total property value
    /// - PhysicalPrecious: quantity = weight, quote.close = price per unit
    /// - Liability: stored as positive, displayed as negative (sign applied at UI layer)
    async fn calculate_alternative_asset_valuation(
        &self,
        holding: &mut Holding,
        base_currency: &str,
        latest_quote_pairs: &HashMap<String, LatestQuotePair>,
        fx_cache: &mut HashMap<(String, String), Option<Decimal>>,
    ) -> Result<()> {
        let instrument = match &holding.instrument {
            Some(inst) => inst,
            None => {
                warn!(
                    "Skipping valuation for alternative asset holding {} without instrument.",
                    holding.id
                );
                return Ok(());
            }
        };
        let asset_id = &instrument.id; // Use ID for quote lookups
        let symbol = &instrument.symbol; // Use symbol for logging
        let quantity = holding.quantity;
        let pos_currency = &holding.local_currency;
        let normalized_position_currency = normalize_currency_code(pos_currency);
        let asset_kind = holding.asset_kind.clone().unwrap_or(AssetKind::Other);
        let context_msg = format!(
            "HoldingValuation [AlternativeAsset {} ({}) ({:?})]",
            symbol, asset_id, asset_kind
        );

        // --- Calculate FX Rate ---
        let fx_rate_local_to_base = self.get_fx_rate(
            pos_currency,
            base_currency,
            &format!("{}: FX Local->Base", context_msg),
            fx_cache,
        );
        holding.fx_rate = fx_rate_local_to_base;

        // --- Calculate Base Cost Basis (If applicable) ---
        if let Some(cost_basis) = &mut holding.cost_basis {
            if holding.translate_observed_basis && cost_basis.base.is_none() {
                cost_basis.base = cost_basis
                    .local
                    .zip(fx_rate_local_to_base)
                    .map(|(cost, rate)| cost * rate);
            }
        }

        // --- Handle Zero Quantity ---
        if quantity == Decimal::ZERO {
            holding.market_value = MonetaryValue::zero();
            holding.price = None;
            holding.unrealized_gain = None;
            holding.unrealized_gain_pct = None;
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
            return Ok(());
        }

        // --- Fetch and Process Quote Data ---
        if let Some(quote_pair) = latest_quote_pairs.get(asset_id) {
            let latest_quote = &quote_pair.latest;

            let (normalized_price, normalized_quote_currency) =
                normalize_amount(latest_quote.close, &latest_quote.currency);

            if normalized_position_currency != normalized_quote_currency {
                warn!(
                    "{}: Holding currency ({}) differs from quote currency ({}). Using quote currency FX for market value conversion.",
                    context_msg, pos_currency, latest_quote.currency
                );
            }

            let fx_rate_quote_to_base = self.get_fx_rate(
                normalized_quote_currency,
                base_currency,
                &format!("{}: FX Quote->Base", context_msg),
                fx_cache,
            );

            let fx_rate_quote_to_local = self.get_fx_rate(
                normalized_quote_currency,
                pos_currency,
                &format!("{}: FX Quote->Local", context_msg),
                fx_cache,
            );

            // --- Calculate Market Value ---
            // For all alternative assets: market_value = quantity * unit_price
            // Property: quote.close = total property value, user's share = quantity (fraction) * close
            // PhysicalPrecious: quote.close = price per unit (oz/g/kg)
            // Vehicle/Collectible/Liability/Other: quote.close = unit value, quantity usually 1
            let market_value_quote_major = normalized_price * quantity;

            let market_value_local =
                fx_rate_quote_to_local.map(|rate| market_value_quote_major * rate);
            let market_value_base =
                fx_rate_quote_to_base.map(|rate| market_value_quote_major * rate);
            let market_price_local = fx_rate_quote_to_local.map(|rate| normalized_price * rate);
            holding.price = market_price_local;

            holding.market_value = MonetaryValue {
                local: market_value_local,
                base: market_value_base,
            };

            // --- Calculate Gain ---
            // For alternative assets, use purchase_price from metadata if available
            // Otherwise, fall back to lot-based cost_basis
            let gain_calculated = if let Some(purchase_price) = holding.purchase_price {
                // Gain = market_value - (quantity * purchase_price)
                let total_cost_local = quantity * purchase_price;
                let total_cost_base = fx_rate_local_to_base.map(|rate| total_cost_local * rate);

                let unrealized_gain_local =
                    market_value_local.map(|value| value - total_cost_local);
                let unrealized_gain_base = market_value_base
                    .zip(total_cost_base)
                    .map(|(value, cost)| value - cost);

                holding.unrealized_gain = Some(MonetaryValue {
                    local: unrealized_gain_local,
                    base: unrealized_gain_base,
                });

                holding.unrealized_gain_pct =
                    gain_pct_from_basis(unrealized_gain_local, Some(total_cost_local));
                true
            } else if let Some(cost_basis) = &holding.cost_basis {
                // Fall back to lot-based cost basis calculation
                let cost_basis_base = cost_basis.base;

                let unrealized_gain_local = market_value_local
                    .zip(cost_basis.local)
                    .map(|(value, cost)| value - cost);
                let unrealized_gain_base = market_value_base
                    .zip(cost_basis_base)
                    .map(|(value, cost)| value - cost);

                holding.unrealized_gain = Some(MonetaryValue {
                    local: unrealized_gain_local,
                    base: unrealized_gain_base,
                });

                holding.unrealized_gain_pct =
                    gain_pct_from_basis(unrealized_gain_local, cost_basis.local);
                true
            } else {
                // No purchase_price and no cost_basis - gain is N/A
                false
            };

            if !gain_calculated {
                holding.unrealized_gain = None;
                holding.unrealized_gain_pct = None;
                debug!(
                    "{}: No purchase_price or cost_basis available. Gain shown as N/A.",
                    context_msg
                );
            }

            // --- Day Change ---
            // Alternative assets typically don't have daily price changes (manual valuations)
            // Set to None/zero to indicate N/A
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
        } else {
            warn!(
                "{}: Quote data missing. Market valuation incomplete.",
                context_msg
            );
            holding.market_value = MonetaryValue::unavailable();
            holding.price = None;
            holding.unrealized_gain = None;
            holding.unrealized_gain_pct = None;
            holding.day_change = None;
            holding.day_change_pct = None;
            holding.prev_close_value = None;
        }

        holding.realized_gain = None;
        holding.realized_gain_pct = None;
        holding.total_gain = holding.unrealized_gain.clone();
        holding.total_gain_pct = holding.unrealized_gain_pct;

        Ok(())
    }

    fn calculate_cash_valuation(
        &self,
        holding: &mut Holding,
        base_currency: &str,
        fx_cache: &mut HashMap<(String, String), Option<Decimal>>,
    ) -> Result<()> {
        let cash_currency = &holding.local_currency;
        let cash_amount = holding.quantity;
        let context_msg = format!("HoldingValuation [CASH {}]", cash_currency);
        debug!("{}: Processing cash valuation.", context_msg);

        holding.price = Some(dec!(1.0));

        let fx_rate_cash_to_base =
            self.get_fx_rate(cash_currency, base_currency, &context_msg, fx_cache);
        holding.fx_rate = fx_rate_cash_to_base;

        let value_base = fx_rate_cash_to_base.map(|rate| cash_amount * rate);

        holding.market_value.base = value_base;
        holding.market_value.local = Some(cash_amount);

        if let Some(cost_basis) = &mut holding.cost_basis {
            cost_basis.base = value_base;
            cost_basis.local = Some(cash_amount);
        } else {
            warn!(
                "{}: Cost basis was missing for cash, initializing.",
                context_msg
            );
            holding.cost_basis = Some(MonetaryValue {
                local: Some(cash_amount),
                base: value_base,
            });
        }

        if let Some(prev_close) = &mut holding.prev_close_value {
            prev_close.base = value_base;
            prev_close.local = Some(cash_amount);
        } else {
            warn!(
                "{}: Previous close value was missing for cash, initializing.",
                context_msg
            );
            holding.prev_close_value = Some(MonetaryValue {
                local: Some(cash_amount),
                base: value_base,
            });
        }

        holding.unrealized_gain = Some(MonetaryValue::zero());
        holding.unrealized_gain_pct = Some(Decimal::ZERO);
        holding.day_change = Some(MonetaryValue::zero());
        holding.day_change_pct = Some(Decimal::ZERO);
        holding.realized_gain = Some(MonetaryValue::zero());
        holding.realized_gain_pct = Some(Decimal::ZERO);
        holding.total_gain = Some(MonetaryValue::zero());
        holding.total_gain_pct = Some(Decimal::ZERO);

        Ok(())
    }
}

/// Returns true if the holding metadata indicates an option contract that has expired.
fn is_expired_option(metadata: Option<&serde_json::Value>, today: NaiveDate) -> bool {
    let spec = metadata
        .and_then(|m| m.get("option"))
        .and_then(|o| o.get("expiration"))
        .and_then(|v| v.as_str())
        .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
    matches!(spec, Some(exp) if exp < today)
}
