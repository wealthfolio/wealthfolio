//! Yahoo Finance market data provider.
//!
//! This provider uses the Yahoo Finance API to fetch market data for:
//! - Equities, ETFs and indices (e.g., AAPL, VAS.AX, ^AXJO)
//! - Cryptocurrencies (e.g., BTC-USD)
//! - Foreign exchange rates (e.g., EURUSD=X)
//! - Bonds (e.g., AO28D.BA, quoted as a percentage of par)

mod models;

use std::sync::RwLock;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use lazy_static::lazy_static;
use log::{debug, warn};
use num_traits::FromPrimitive;
use reqwest::header;
use rust_decimal::Decimal;
use serde::Deserialize;
use time::OffsetDateTime;
use urlencoding::encode;
use yahoo_finance_api as yahoo;

use crate::errors::MarketDataError;
use crate::models::{
    to_iso_alpha2, AssetProfile, Coverage, DividendEvent, InstrumentId, InstrumentKind,
    ProviderInstrument, Quote, QuoteContext, SearchResult, SplitEvent, UpcomingDividend,
};
use crate::provider::{MarketDataProvider, ProviderCapabilities, RateLimit};
use crate::resolver::{yahoo_equity_search_queries, yahoo_exchange_to_mic, ResolverChain};

use models::{
    YahooCalendarEvents, YahooPriceDetail, YahooQuoteSummaryResponse, YahooQuoteSummaryResult,
    YahooTopHoldings,
};

// ============================================================================
// Crumb/Cookie Authentication
// ============================================================================

/// Cached Yahoo authentication data
#[derive(Debug, Clone)]
struct CrumbData {
    cookie: String,
    crumb: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct YahooSearchResponseRaw {
    #[serde(default)]
    quotes: Vec<YahooSearchQuoteRaw>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct YahooSearchQuoteRaw {
    symbol: String,
    exchange: Option<String>,
    quote_type: Option<String>,
    #[serde(rename = "shortname")]
    short_name: Option<String>,
    #[serde(rename = "longname")]
    long_name: Option<String>,
    score: Option<f64>,
    currency: Option<String>,
}

lazy_static! {
    /// Global cache for Yahoo authentication crumb
    static ref YAHOO_CRUMB: RwLock<Option<CrumbData>> = RwLock::default();
}

// ============================================================================
// Yahoo Provider
// ============================================================================

/// Yahoo Finance market data provider.
///
/// Provides access to market data for equities, ETFs, indices, cryptocurrencies,
/// and foreign exchange rates through the Yahoo Finance API.
pub struct YahooProvider {
    connector: yahoo::YahooConnector,
}

impl YahooProvider {
    /// Create a new Yahoo Finance provider.
    pub async fn new() -> Result<Self, MarketDataError> {
        let client = crate::provider::http_client_builder()
            .https_only(true)
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36")
            .build()
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to initialize Yahoo HTTP client: {}", e),
            })?;
        let connector = yahoo::YahooConnectorBuilder::build_with_client(client).map_err(|e| {
            MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to initialize Yahoo connector: {}", e),
            }
        })?;
        Ok(Self { connector })
    }

    // ========================================================================
    // Symbol Extraction
    // ========================================================================

    /// Extract the symbol string from a ProviderInstrument.
    fn extract_symbol(&self, instrument: &ProviderInstrument) -> Result<String, MarketDataError> {
        match instrument {
            ProviderInstrument::EquitySymbol { symbol } => Ok(symbol.to_string()),
            ProviderInstrument::CryptoSymbol { symbol } => Ok(symbol.to_string()),
            ProviderInstrument::FxSymbol { symbol } => Ok(symbol.to_string()),
            ProviderInstrument::CryptoPair { symbol, market } => {
                Ok(format!("{}-{}", symbol, market))
            }
            ProviderInstrument::FxPair { from, to } => Ok(format!("{}{}=X", from, to)),
            ProviderInstrument::MetalSymbol { symbol, .. } => Ok(symbol.to_string()),
            ProviderInstrument::BondIsin { isin } => Ok(isin.to_string()),
        }
    }

    /// Convert a Yahoo error to a MarketDataError, detecting rate limits.
    fn convert_yahoo_error(&self, e: yahoo::YahooError, symbol: &str) -> MarketDataError {
        let error_msg = e.to_string();

        // Detect no-data boundary from Yahoo API error message
        if error_msg.contains("Data doesn't exist for startDate")
            || error_msg.contains("No data found, symbol may be delisted")
        {
            return MarketDataError::NoDataForRange;
        }

        // Detect rate limiting from error message
        if error_msg.contains("Too many requests")
            || error_msg.contains("rate limit")
            || error_msg.contains("429")
        {
            return MarketDataError::RateLimited {
                provider: "YAHOO".to_string(),
            };
        }

        // Handle known error types
        if matches!(e, yahoo::YahooError::NoQuotes | yahoo::YahooError::NoResult) {
            return MarketDataError::SymbolNotFound(symbol.to_string());
        }

        MarketDataError::ProviderError {
            provider: "YAHOO".to_string(),
            message: error_msg,
        }
    }

    // ========================================================================
    // Crumb/Cookie Authentication
    // ========================================================================

    /// Ensure we have a valid Yahoo authentication crumb.
    async fn ensure_crumb(&self) -> Result<CrumbData, MarketDataError> {
        // Check if we have a cached crumb
        {
            let guard = YAHOO_CRUMB
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(crumb) = guard.as_ref() {
                return Ok(crumb.clone());
            }
        }

        // Fetch new crumb
        self.fetch_crumb().await
    }

    /// Fetch a new Yahoo authentication crumb.
    async fn fetch_crumb(&self) -> Result<CrumbData, MarketDataError> {
        let client = wealthfolio_http::client();

        // Step 1: Get cookie from fc.yahoo.com
        let response = client
            .get("https://fc.yahoo.com")
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to get cookie: {}", e),
            })?;

        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.split_once(';').map(|(v, _)| v.to_string()))
            .ok_or_else(|| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: "Failed to parse Yahoo cookie".to_string(),
            })?;

        // Step 2: Get crumb using cookie
        let crumb = client
            .get("https://query1.finance.yahoo.com/v1/test/getcrumb")
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to get crumb: {}", e),
            })?
            .text()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to read crumb: {}", e),
            })?;

        let crumb_data = CrumbData { cookie, crumb };

        // Cache it
        let mut guard = YAHOO_CRUMB
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(crumb_data.clone());

        Ok(crumb_data)
    }

    /// Clear the cached crumb (used when authentication fails)
    fn clear_crumb(&self) {
        let mut guard = YAHOO_CRUMB
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }

    // ========================================================================
    // Dividend Fetching
    // ========================================================================

    /// Fetch dividend events for a symbol in the requested date range.
    pub async fn fetch_dividends(
        &self,
        symbol: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<DividendEvent>, MarketDataError> {
        let crumb_data = self.ensure_crumb().await?;

        let encoded = urlencoding::encode(symbol);
        let url = format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{}?interval=1d&period1={}&period2={}&events=div&crumb={}",
            encoded,
            start.timestamp(),
            end.timestamp(),
            urlencoding::encode(&crumb_data.crumb)
        );

        let client = wealthfolio_http::client();
        let resp = client
            .get(&url)
            .header(header::ACCEPT, "application/json")
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header(header::COOKIE, &crumb_data.cookie)
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to fetch dividends: {}", e),
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.clear_crumb();
        }
        if !status.is_success() {
            return Err(MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Yahoo returned {}", status),
            });
        }

        let text = resp
            .text()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to read dividends response: {}", e),
            })?;

        parse_dividends_response(symbol, &text)
    }

    /// Fetch the next dividend's dates using the quoteSummary API, which does
    /// not give its amount.
    async fn fetch_upcoming_dividends(
        &self,
        symbol: &str,
    ) -> Result<Vec<UpcomingDividend>, MarketDataError> {
        let crumb = self.ensure_crumb().await?;
        let url = format!(
            "https://query1.finance.yahoo.com/v10/finance/quoteSummary/{}?modules=calendarEvents&crumb={}",
            encode(symbol),
            encode(&crumb.crumb)
        );
        let failed = |message: String| MarketDataError::ProviderError {
            provider: "YAHOO".to_string(),
            message,
        };

        let response = wealthfolio_http::client()
            .get(&url)
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header(header::COOKIE, &crumb.cookie)
            .send()
            .await
            .map_err(|e| failed(format!("Upcoming dividends request failed: {}", e)))?;

        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            self.clear_crumb();
        }
        // Yahoo has this calendar for companies only; another provider may know
        // the distributions of a fund.
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(MarketDataError::NotSupported {
                operation: "upcoming_dividends".to_string(),
                provider: "YAHOO".to_string(),
            });
        }
        if !status.is_success() {
            return Err(failed(format!("Yahoo returned {}", status)));
        }

        let data: YahooQuoteSummaryResponse = response
            .json()
            .await
            .map_err(|e| failed(format!("Failed to parse upcoming dividends: {}", e)))?;
        Ok(data
            .quote_summary
            .result
            .into_iter()
            .next()
            .and_then(|result| result.calendar_events)
            .and_then(|events| upcoming_dividend(&events))
            .filter(|dividend| dividend.is_due(Utc::now().date_naive()))
            .into_iter()
            .collect())
    }

    // ========================================================================
    // Quote Fetching
    // ========================================================================

    /// Convert chrono DateTime<Utc> to time::OffsetDateTime for the Yahoo API.
    fn chrono_to_offset_datetime(dt: DateTime<Utc>) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(dt.timestamp())
            .unwrap_or_else(|_| OffsetDateTime::now_utc())
    }

    /// A bond is classified from the quote context, not only the resolved
    /// provider instrument: a Bond asset can carry a YAHOO `EquitySymbol`
    /// override (e.g. `AO28D.BA`), which the resolver passes through
    /// unchanged, and it must still scale and fail over as a bond.
    fn is_bond(context: &QuoteContext, instrument: &ProviderInstrument) -> bool {
        matches!(context.instrument, InstrumentId::Bond { .. })
            || matches!(instrument, ProviderInstrument::BondIsin { .. })
    }

    /// Yahoo quotes bonds as a percentage of par (e.g. 82.69), while
    /// Wealthfolio stores prices per nominal unit, so bond prices scale
    /// by 1/100. This mirrors the Börse Frankfurt provider.
    fn bond_price_scale(is_bond: bool) -> f64 {
        if is_bond {
            0.01
        } else {
            1.0
        }
    }

    /// Downgrade a bond miss to `NoDataForRange` so the registry fails
    /// over to the next provider (e.g. Börse Frankfurt, which lists many
    /// bonds Yahoo does not). `SymbolNotFound` is terminal
    /// (`RetryClass::Never`); `NoDataForRange` is not
    /// (`RetryClass::NextProvider`). Non-bond errors pass through.
    fn bond_fallback_error(is_bond: bool, error: MarketDataError) -> MarketDataError {
        if is_bond && matches!(error, MarketDataError::SymbolNotFound(_)) {
            MarketDataError::NoDataForRange
        } else {
            error
        }
    }

    /// Convert a Yahoo quote to our Quote model, scaling prices by
    /// `price_scale` (1/100 for bonds, 1 otherwise).
    fn yahoo_quote_to_quote(
        &self,
        yahoo_quote: yahoo::Quote,
        currency: String,
        price_scale: f64,
    ) -> Result<Quote, MarketDataError> {
        // Validate timestamp
        let timestamp: DateTime<Utc> = Utc
            .timestamp_opt(yahoo_quote.timestamp, 0)
            .single()
            .ok_or_else(|| MarketDataError::ValidationFailed {
                message: format!("Invalid timestamp: {}", yahoo_quote.timestamp),
            })?;

        // Close price is required
        let close = Decimal::from_f64_retain(yahoo_quote.close * price_scale).ok_or_else(|| {
            MarketDataError::ValidationFailed {
                message: format!(
                    "Failed to convert close price {} to Decimal",
                    yahoo_quote.close
                ),
            }
        })?;

        Ok(Quote {
            timestamp,
            open: Decimal::from_f64_retain(yahoo_quote.open * price_scale),
            high: Decimal::from_f64_retain(yahoo_quote.high * price_scale),
            low: Decimal::from_f64_retain(yahoo_quote.low * price_scale),
            close,
            volume: Decimal::from_u64(yahoo_quote.volume),
            currency,
            source: "YAHOO".to_string(),
        })
    }

    /// Yahoo timestamps daily stock, ETF and index bars at the exchange open,
    /// which can fall on the previous UTC day. Quote IDs, storage, valuations
    /// and benchmark comparisons use the UTC date of the timestamp.
    fn align_equity_history(
        quotes: &mut Vec<Quote>,
        instrument: &InstrumentId,
        chart: &yahoo::YQuoteBlock,
        start: NaiveDate,
        end: NaiveDate,
    ) {
        let meta = &chart.meta;
        if !matches!(instrument, InstrumentId::Equity { .. })
            || !matches!(meta.instrument_type.as_str(), "EQUITY" | "ETF" | "INDEX")
        {
            return;
        }
        let Ok(zone) = meta.exchange_timezone_name.parse::<Tz>() else {
            return;
        };

        // Yahoo sometimes provides a completed ETF session's price only in metadata.
        // quotes() drops null closes, but the raw chart still has the session open.
        if meta.instrument_type == "ETF" {
            if let Some(close) = Self::completed_etf_close(chart, zone) {
                let day = close.timestamp.with_timezone(&zone).date_naive();
                if quotes
                    .last()
                    .is_none_or(|q| q.timestamp.with_timezone(&zone).date_naive() < day)
                {
                    quotes.push(close);
                }
            }
        }

        quotes.retain_mut(|quote| {
            let day = quote.timestamp.with_timezone(&zone).date_naive();
            // A UTC request can also include the next local session's open.
            if !(start..=end).contains(&day) {
                return false;
            }
            if day != quote.timestamp.date_naive() {
                // Use the same noon UTC convention as date-only imports.
                quote.timestamp = day.and_hms_opt(12, 0, 0).expect("noon is valid").and_utc();
            }
            true
        });

        // A session open and a later live update can now share a day. Keep
        // the last bar in Yahoo's chronological response, including on reset.
        quotes.dedup_by(|later, earlier| {
            if later.timestamp.date_naive() != earlier.timestamp.date_naive() {
                return false;
            }
            std::mem::swap(earlier, later);
            true
        });
    }

    fn completed_etf_close(chart: &yahoo::YQuoteBlock, zone: Tz) -> Option<Quote> {
        let meta = &chart.meta;
        let session = &meta.current_trading_period.regular;
        let time = meta.regular_market_time?;
        let bar = *chart.timestamp.as_ref()?.last()?;
        if session.start >= session.end || bar != i64::from(session.start) || time < session.end {
            return None;
        }
        let open = DateTime::from_timestamp(bar, 0)?;
        let update = DateTime::from_timestamp(i64::from(time), 0)?;
        if open.with_timezone(&zone).date_naive() != update.with_timezone(&zone).date_naive() {
            return None;
        }
        let price = Decimal::from_f64(meta.regular_market_price?)?;
        if price <= Decimal::ZERO {
            return None;
        }
        Some(Quote::new(
            open,
            price,
            meta.currency.clone()?,
            "YAHOO".into(),
        ))
    }

    fn map_raw_search_quote(item: YahooSearchQuoteRaw) -> Option<SearchResult> {
        let symbol = item.symbol.trim();
        if symbol.is_empty() {
            return None;
        }

        let name = item
            .long_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| item.short_name.filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| symbol.to_string());

        let exchange = item.exchange.unwrap_or_default();
        let quote_type = item.quote_type.unwrap_or_else(|| "UNKNOWN".to_string());

        let mut result = SearchResult::new(symbol.to_string(), name, &exchange, quote_type)
            .with_data_source("YAHOO");

        // Derive MIC from Yahoo exchange code (e.g., NMS→XNAS, TOR→XTSE)
        if let Some(mic) = yahoo_exchange_to_mic(&exchange) {
            result = result.with_exchange_mic(mic.into_owned());
        }

        if let Some(score) = item.score {
            result = result.with_score(score);
        }

        if let Some(currency) = item.currency.filter(|c| !c.trim().is_empty()) {
            result = result.with_currency(currency);
        }

        Some(result)
    }

    fn parse_raw_search_payload(payload: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let parsed: YahooSearchResponseRaw =
            serde_json::from_str(payload).map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to parse Yahoo search payload: {}", e),
            })?;

        Ok(parsed
            .quotes
            .into_iter()
            .filter_map(Self::map_raw_search_quote)
            .collect())
    }

    async fn search_raw_with_currency(
        &self,
        encoded_query: &str,
    ) -> Result<Vec<SearchResult>, MarketDataError> {
        let url = format!(
            "https://query2.finance.yahoo.com/v1/finance/search?q={}",
            encoded_query
        );

        let payload = wealthfolio_http::client()
            .get(&url)
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Yahoo raw search request failed: {}", e),
            })?
            .text()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Yahoo raw search body read failed: {}", e),
            })?;

        Self::parse_raw_search_payload(&payload)
    }

    /// Fetch latest quote using primary method (library API).
    async fn fetch_latest_quote_primary(
        &self,
        symbol: &str,
        context: &QuoteContext,
        price_scale: f64,
        is_bond: bool,
    ) -> Result<Quote, MarketDataError> {
        let response = self
            .connector
            .get_latest_quotes(symbol, "1d")
            .await
            .map_err(|e| Self::bond_fallback_error(is_bond, self.convert_yahoo_error(e, symbol)))?;

        // Prefer Yahoo's own currency from response metadata over resolver chain
        let currency = response
            .metadata()
            .ok()
            .and_then(|m| m.currency)
            .unwrap_or_else(|| ResolverChain::new().quote_currency(&"YAHOO".into(), context));

        let yahoo_quote = response.last_quote().map_err(|e| {
            warn!("No quotes returned for {}: {}", symbol, e);
            Self::bond_fallback_error(is_bond, MarketDataError::SymbolNotFound(symbol.to_string()))
        })?;

        self.yahoo_quote_to_quote(yahoo_quote, currency, price_scale)
    }

    /// Fetch latest quote using backup method (quoteSummary API).
    async fn fetch_latest_quote_backup(
        &self,
        symbol: &str,
        context: &QuoteContext,
        price_scale: f64,
        is_bond: bool,
    ) -> Result<Quote, MarketDataError> {
        let crumb = self.ensure_crumb().await?;

        let url = format!(
            "https://query1.finance.yahoo.com/v10/finance/quoteSummary/{}?modules=price&crumb={}",
            encode(symbol),
            encode(&crumb.crumb)
        );

        let client = wealthfolio_http::client();
        let response = client
            .get(&url)
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header(header::COOKIE, &crumb.cookie)
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Backup quote request failed: {}", e),
            })?;

        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.clear_crumb();
            return Err(MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: "Yahoo authentication expired".to_string(),
            });
        }

        let data: YahooQuoteSummaryResponse =
            response
                .json()
                .await
                .map_err(|e| MarketDataError::ProviderError {
                    provider: "YAHOO".to_string(),
                    message: format!("Failed to parse backup quote response: {}", e),
                })?;

        let price = data
            .quote_summary
            .result
            .first()
            .and_then(|r| r.price.as_ref())
            .ok_or_else(|| {
                Self::bond_fallback_error(
                    is_bond,
                    MarketDataError::SymbolNotFound(symbol.to_string()),
                )
            })?;

        // Extract currency: API response > context hint (derived from MIC)
        let currency = price
            .currency
            .clone()
            .unwrap_or_else(|| ResolverChain::new().quote_currency(&"YAHOO".into(), context));

        // A missing backup price is a provider-local miss: for bonds it
        // must fail over (`NoDataForRange`), not terminate. A present but
        // invalid price stays `ValidationFailed` for every instrument.
        let close = match price.regular_market_price.as_ref().and_then(|p| p.raw) {
            Some(raw) => Decimal::from_f64_retain(raw * price_scale).ok_or_else(|| {
                MarketDataError::ValidationFailed {
                    message: "No valid price in backup response".to_string(),
                }
            })?,
            None if is_bond => return Err(MarketDataError::NoDataForRange),
            None => {
                return Err(MarketDataError::ValidationFailed {
                    message: "No valid price in backup response".to_string(),
                });
            }
        };

        let timestamp = price
            .regular_market_time
            .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
            .unwrap_or_else(Utc::now);

        Ok(Quote {
            timestamp,
            open: price
                .regular_market_open
                .as_ref()
                .and_then(|p| p.raw)
                .and_then(|v| Decimal::from_f64_retain(v * price_scale)),
            high: price
                .regular_market_day_high
                .as_ref()
                .and_then(|p| p.raw)
                .and_then(|v| Decimal::from_f64_retain(v * price_scale)),
            low: price
                .regular_market_day_low
                .as_ref()
                .and_then(|p| p.raw)
                .and_then(|v| Decimal::from_f64_retain(v * price_scale)),
            close,
            volume: price
                .regular_market_volume
                .as_ref()
                .and_then(|p| p.raw)
                .and_then(Decimal::from_f64_retain),
            currency,
            source: "YAHOO".to_string(),
        })
    }

    // ========================================================================
    // Profile Fetching
    // ========================================================================

    /// Fetch profile using quoteSummary API (richest data source).
    async fn fetch_quote_summary_profile(
        &self,
        symbol: &str,
    ) -> Result<AssetProfile, MarketDataError> {
        let crumb = self.ensure_crumb().await?;

        let url = format!(
            "https://query1.finance.yahoo.com/v10/finance/quoteSummary/{}?modules=price,summaryProfile,summaryDetail,topHoldings&crumb={}",
            encode(symbol),
            encode(&crumb.crumb)
        );

        let client = wealthfolio_http::client();
        let response = client
            .get(&url)
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header(header::COOKIE, &crumb.cookie)
            .send()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Profile request failed: {}", e),
            })?;

        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.clear_crumb();
            return Err(MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: "Yahoo authentication expired".to_string(),
            });
        }

        // Get response text first for debugging
        let response_text = response
            .text()
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: format!("Failed to read profile response: {}", e),
            })?;

        let data: YahooQuoteSummaryResponse =
            serde_json::from_str(&response_text).map_err(|e| {
                warn!(
                    "[YAHOO] Failed to parse quoteSummary for {}: {}. Response: {}",
                    symbol,
                    e,
                    &response_text[..response_text.floor_char_boundary(1000)]
                );
                MarketDataError::ProviderError {
                    provider: "YAHOO".to_string(),
                    message: format!("Failed to parse profile response: {}", e),
                }
            })?;

        let result = data
            .quote_summary
            .result
            .into_iter()
            .next()
            .ok_or_else(|| MarketDataError::SymbolNotFound(symbol.to_string()))?;

        self.map_quote_summary_to_profile(symbol, &result)
    }

    /// Fetch profile using search (last resort, minimal data).
    async fn fetch_search_profile(&self, symbol: &str) -> Result<AssetProfile, MarketDataError> {
        let encoded_symbol = encode(symbol);
        let result = self
            .connector
            .search_ticker(&encoded_symbol)
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: e.to_string(),
            })?;

        let item = result
            .quotes
            .iter()
            .find(|q| q.symbol == symbol)
            .ok_or_else(|| MarketDataError::SymbolNotFound(symbol.to_string()))?;

        Ok(AssetProfile {
            source: Some("YAHOO".to_string()),
            name: format_name(
                Some(&item.long_name),
                &item.quote_type,
                Some(&item.short_name),
                symbol,
            ),
            quote_type: Some(item.quote_type.to_uppercase()),
            // Search carries no currency, but it does name the exchange.
            exchange: Some(item.exchange.clone()),
            ..Default::default()
        })
    }

    /// Map quoteSummary result to AssetProfile.
    fn map_quote_summary_to_profile(
        &self,
        symbol: &str,
        result: &YahooQuoteSummaryResult,
    ) -> Result<AssetProfile, MarketDataError> {
        let price = result.price.as_ref();
        let summary = result.summary_profile.as_ref();
        let detail = result.summary_detail.as_ref();
        let top_holdings = result.top_holdings.as_ref();

        // Get quote type for name formatting and classification
        let quote_type = price
            .and_then(|p| p.quote_type.as_ref())
            .map(|s| s.as_str())
            .unwrap_or("");
        let quote_type_upper = quote_type.to_uppercase();

        // Format name
        let name = format_name(
            price.and_then(|p| p.long_name.as_deref()),
            quote_type,
            price.and_then(|p| p.short_name.as_deref()),
            symbol,
        );

        // Build sector/sectors and asset allocation based on asset type
        let (sector, sectors, asset_allocation) = match quote_type_upper.as_str() {
            "ETF" | "MUTUALFUND" => {
                // For ETFs/Mutual Funds: extract sector weightings from topHoldings
                let sectors_json = top_holdings.and_then(|th| {
                    if th.sector_weightings.is_empty() {
                        return None;
                    }
                    let sector_data: Vec<serde_json::Value> = th
                        .sector_weightings
                        .iter()
                        .flat_map(|sw| {
                            sw.iter().filter_map(|(sector_name, weight)| {
                                weight.raw.map(|w| {
                                    serde_json::json!({
                                        "name": format_sector(sector_name),
                                        "weight": w
                                    })
                                })
                            })
                        })
                        .collect();
                    if sector_data.is_empty() {
                        None
                    } else {
                        serde_json::to_string(&sector_data).ok()
                    }
                });
                (
                    None,
                    sectors_json,
                    top_holdings.and_then(asset_allocation_json),
                )
            }
            _ => {
                // For stocks: use single sector from summaryProfile
                let sector = summary
                    .and_then(|s| s.sector.as_ref())
                    .map(|s| format_sector(s));
                (sector, None, None)
            }
        };

        let profile = AssetProfile {
            source: Some("YAHOO".to_string()),
            name,
            quote_type: price
                .and_then(|p| p.quote_type.clone())
                .map(|t| t.to_uppercase()),
            // Which listing Yahoo actually matched. Carried so the caller can
            // check it against the instrument that was requested.
            currency: price.and_then(|p| p.currency.clone()),
            exchange: price.and_then(|p| p.exchange.clone()),
            sector,
            sectors,
            asset_allocation,
            industry: summary.and_then(|s| s.industry.clone()),
            website: summary.and_then(|s| s.website.clone()),
            description: summary
                .and_then(|s| s.long_business_summary.clone().or(s.description.clone())),
            // Yahoo sends a display name ("United States"), the field documents
            // an ISO 3166-1 alpha-2 code. Keep the raw name when it resolves to
            // nothing rather than drop a country we simply cannot spell.
            country: summary.and_then(|s| s.country.as_deref()).map(|c| {
                to_iso_alpha2(c)
                    .map(str::to_string)
                    .unwrap_or_else(|| c.to_string())
            }),
            employees: summary.and_then(|s| s.full_time_employees),
            // Financial metrics from summaryDetail (extract .raw from YahooPriceDetail)
            market_cap: detail.and_then(|d| d.market_cap.as_ref().and_then(|v| v.raw)),
            pe_ratio: detail.and_then(|d| d.trailing_pe.as_ref().and_then(|v| v.raw)),
            dividend_yield: detail.and_then(|d| d.dividend_yield.as_ref().and_then(|v| v.raw)),
            week_52_high: detail.and_then(|d| d.fifty_two_week_high.as_ref().and_then(|v| v.raw)),
            week_52_low: detail.and_then(|d| d.fifty_two_week_low.as_ref().and_then(|v| v.raw)),
            ..Default::default()
        };

        // Log mapped profile for debugging
        debug!(
            "[YAHOO PROFILE MAPPED] symbol={}, name={:?}, quote_type={:?}, sector={:?}, sectors={:?}, industry={:?}, country={:?}, description_len={:?}",
            symbol,
            profile.name,
            profile.quote_type,
            profile.sector,
            profile.sectors.as_ref().map(|s| if s.len() > 100 { format!("{}...", &s[..s.floor_char_boundary(100)]) } else { s.clone() }),
            profile.industry,
            profile.country,
            profile.description.as_ref().map(|d| d.len())
        );

        Ok(profile)
    }

    async fn search_single(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let encoded_query = encode(query);

        debug!("Searching Yahoo for '{}'", query);

        // First try raw endpoint parsing so we can preserve currency (e.g., GBP vs GBp on LSE ETFs).
        match self.search_raw_with_currency(&encoded_query).await {
            Ok(results) if !results.is_empty() => return Ok(results),
            Ok(_) => debug!(
                "Yahoo raw search returned no quotes for '{}', falling back to connector API",
                query
            ),
            Err(e) => debug!(
                "Yahoo raw search failed for '{}': {}. Falling back to connector API",
                query, e
            ),
        }

        let result = self
            .connector
            .search_ticker(&encoded_query)
            .await
            .map_err(|e| MarketDataError::ProviderError {
                provider: "YAHOO".to_string(),
                message: e.to_string(),
            })?;

        let search_results = result
            .quotes
            .iter()
            .map(|item| {
                let mut r = SearchResult::new(
                    &item.symbol,
                    &item.long_name,
                    &item.exchange,
                    &item.quote_type,
                )
                .with_score(item.score)
                .with_data_source("YAHOO");
                if let Some(mic) = yahoo_exchange_to_mic(&item.exchange) {
                    r = r.with_exchange_mic(mic.into_owned());
                }
                r
            })
            .collect();

        Ok(search_results)
    }
}

/// The dividend Yahoo's calendar has. Its two dates are not always of the same
/// one: a payment before the ex-date is the previous dividend's.
fn upcoming_dividend(events: &YahooCalendarEvents) -> Option<UpcomingDividend> {
    let date = |detail: &Option<YahooPriceDetail>| {
        DateTime::from_timestamp(detail.as_ref()?.raw? as i64, 0).map(|date| date.date_naive())
    };
    let ex_date = date(&events.ex_dividend_date)?;
    Some(UpcomingDividend {
        ex_date,
        payment_date: date(&events.dividend_date).filter(|payment| *payment >= ex_date),
        amount: None,
        currency: None,
    })
}

/// Parses a Yahoo chart response requested with `events=div` into dividend
/// events, each in the currency of Yahoo's chart (`meta.currency`): pence
/// (`GBp`) for most London lines, `ZAc` for Johannesburg, `ILA` for Tel Aviv.
fn parse_dividends_response(
    symbol: &str,
    text: &str,
) -> Result<Vec<DividendEvent>, MarketDataError> {
    use std::collections::HashMap;

    #[derive(serde::Deserialize)]
    struct DivItem {
        amount: f64,
        date: i64,
    }
    #[derive(serde::Deserialize)]
    struct Events {
        dividends: Option<HashMap<String, DivItem>>,
    }
    #[derive(serde::Deserialize)]
    struct ChartMeta {
        currency: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct ChartResult {
        meta: Option<ChartMeta>,
        events: Option<Events>,
    }
    #[derive(serde::Deserialize)]
    struct ChartError {
        code: String,
        description: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Chart {
        result: Option<Vec<ChartResult>>,
        error: Option<ChartError>,
    }
    #[derive(serde::Deserialize)]
    struct Root {
        chart: Option<Chart>,
    }

    let parsed: Root = serde_json::from_str(text).map_err(|e| MarketDataError::ProviderError {
        provider: "YAHOO".to_string(),
        message: format!("Failed to parse dividends: {}", e),
    })?;

    // Detect Yahoo application-level errors (HTTP 200 with result: null + error object).
    // Without this check, the .and_then chain below silently returns Ok([]) for
    // invalid/delisted symbols and auth failures, masking real errors from callers.
    if let Some(chart_error) = parsed.chart.as_ref().and_then(|c| c.error.as_ref()) {
        let code = chart_error.code.to_ascii_lowercase();
        let description = chart_error.description.as_deref().unwrap_or("");

        // "Bad Request" + date-range description → no data in range
        if description.contains("Data doesn't exist for startDate") {
            return Err(MarketDataError::NoDataForRange);
        }

        // "Not Found" → symbol doesn't exist or is delisted
        if code.contains("not found") || code.contains("no data") {
            return Err(MarketDataError::SymbolNotFound(symbol.to_string()));
        }

        let display_description = if description.is_empty() {
            &chart_error.code
        } else {
            description
        };
        return Err(MarketDataError::ProviderError {
            provider: "YAHOO".to_string(),
            message: format!("chart error {}: {}", chart_error.code, display_description),
        });
    }

    let Some(chart_result) = parsed
        .chart
        .and_then(|c| c.result)
        .and_then(|r| r.into_iter().next())
    else {
        return Ok(Vec::new());
    };
    let currency = chart_result
        .meta
        .and_then(|m| m.currency)
        .filter(|c| !c.trim().is_empty());
    let divs = chart_result
        .events
        .and_then(|e| e.dividends)
        .unwrap_or_default();

    let mut result: Vec<DividendEvent> = divs
        .into_values()
        .map(|d| DividendEvent {
            amount: d.amount,
            date: d.date,
            currency: currency.clone(),
        })
        .collect();
    result.sort_by_key(|d| d.date);
    Ok(result)
}

// ============================================================================
// MarketDataProvider Implementation
// ============================================================================

#[async_trait]
impl MarketDataProvider for YahooProvider {
    fn id(&self) -> &'static str {
        "YAHOO"
    }

    fn priority(&self) -> u8 {
        1
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            instrument_kinds: &[
                InstrumentKind::Equity,
                InstrumentKind::Crypto,
                InstrumentKind::Fx,
                InstrumentKind::Option,
                InstrumentKind::Metal,
                InstrumentKind::Bond,
            ],
            coverage: Coverage::global_best_effort(),
            supports_latest: true,
            supports_historical: true,
            supports_search: true,
            supports_profile: true,
            supports_dividends: true,
            supports_upcoming_dividends: true,
        }
    }

    fn rate_limit(&self) -> RateLimit {
        RateLimit {
            requests_per_minute: 2000,
            max_concurrency: 10,
            min_delay: Duration::from_millis(25),
        }
    }

    async fn get_latest_quote(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
    ) -> Result<Quote, MarketDataError> {
        let symbol = self.extract_symbol(&instrument)?;
        let is_bond = Self::is_bond(context, &instrument);
        let price_scale = Self::bond_price_scale(is_bond);

        debug!("Fetching latest quote for {} from Yahoo", symbol);

        // Try primary method first
        match self
            .fetch_latest_quote_primary(&symbol, context, price_scale, is_bond)
            .await
        {
            Ok(quote) => return Ok(quote),
            Err(e) => {
                debug!(
                    "Primary quote fetch failed for {}: {}, trying backup",
                    symbol, e
                );
            }
        }

        // Fallback to quoteSummary price data
        self.fetch_latest_quote_backup(&symbol, context, price_scale, is_bond)
            .await
    }

    async fn get_historical_quotes(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Quote>, MarketDataError> {
        let symbol = self.extract_symbol(&instrument)?;
        let is_bond = Self::is_bond(context, &instrument);
        let price_scale = Self::bond_price_scale(is_bond);

        debug!(
            "Fetching historical quotes for {} from {} to {} from Yahoo",
            symbol,
            start.format("%Y-%m-%d"),
            end.format("%Y-%m-%d")
        );

        // Skip cash symbols
        if symbol.starts_with("CASH:") {
            return Ok(vec![]);
        }

        let start_time = Self::chrono_to_offset_datetime(start);
        let end_time = Self::chrono_to_offset_datetime(end);

        let response = self
            .connector
            .get_quote_history(&symbol, start_time, end_time)
            .await
            .map_err(|e| {
                Self::bond_fallback_error(is_bond, self.convert_yahoo_error(e, &symbol))
            })?;

        // Prefer Yahoo's own currency from response metadata over resolver chain
        let chart = response.chart.result.as_ref().and_then(|r| r.first());
        let currency = chart
            .and_then(|block| block.meta.currency.clone())
            .unwrap_or_else(|| ResolverChain::new().quote_currency(&"YAHOO".into(), context));

        match response.quotes() {
            Ok(yahoo_quotes) => {
                let mut quotes: Vec<Quote> = yahoo_quotes
                    .into_iter()
                    .filter_map(|q| {
                        match self.yahoo_quote_to_quote(q, currency.clone(), price_scale) {
                            Ok(quote) => Some(quote),
                            Err(e) => {
                                warn!("Skipping quote due to conversion error: {:?}", e);
                                None
                            }
                        }
                    })
                    .collect();

                if let Some(block) = chart {
                    Self::align_equity_history(
                        &mut quotes,
                        &context.instrument,
                        block,
                        start.date_naive(),
                        end.date_naive(),
                    );
                }

                if quotes.is_empty() {
                    return Err(MarketDataError::NoDataForRange);
                }

                Ok(quotes)
            }
            Err(yahoo::YahooError::NoQuotes) => {
                warn!(
                    "No historical quotes returned for '{}' between {} and {}",
                    symbol,
                    start.format("%Y-%m-%d"),
                    end.format("%Y-%m-%d")
                );
                Err(MarketDataError::NoDataForRange)
            }
            Err(e) => Err(Self::bond_fallback_error(
                is_bond,
                self.convert_yahoo_error(e, &symbol),
            )),
        }
    }

    async fn get_splits(
        &self,
        _context: &QuoteContext,
        instrument: ProviderInstrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<SplitEvent>, MarketDataError> {
        let symbol = self.extract_symbol(&instrument)?;

        if symbol.starts_with("CASH:") {
            return Ok(vec![]);
        }

        let start_time = Self::chrono_to_offset_datetime(start);
        let end_time = Self::chrono_to_offset_datetime(end);

        // Use 3mo interval to minimize OHLCV data in the response (~200 bars max)
        // while still returning all split events within the requested date range.
        let response = self
            .connector
            .get_quote_history_interval(&symbol, start_time, end_time, "3mo")
            .await
            .map_err(|e| self.convert_yahoo_error(e, &symbol))?;

        let splits = match response.splits() {
            Ok(splits) => splits,
            Err(yahoo::YahooError::NoQuotes) => return Ok(vec![]),
            Err(e) => return Err(self.convert_yahoo_error(e, &symbol)),
        };

        let events = splits
            .into_iter()
            .filter_map(|s| {
                let date = chrono::DateTime::from_timestamp(s.date, 0)?.date_naive();
                if s.denominator == 0.0 {
                    warn!(
                        "Skipping split for {} on {} — zero denominator",
                        symbol, date
                    );
                    return None;
                }
                let ratio = Decimal::from_f64(s.numerator / s.denominator)?;
                Some(SplitEvent { date, ratio })
            })
            .collect();

        Ok(events)
    }

    async fn get_dividends(
        &self,
        _context: &QuoteContext,
        instrument: ProviderInstrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<DividendEvent>, MarketDataError> {
        let symbol = match instrument {
            ProviderInstrument::EquitySymbol { symbol } => symbol.to_string(),
            _ => {
                return Err(MarketDataError::NotSupported {
                    operation: "dividends".to_string(),
                    provider: self.id().to_string(),
                });
            }
        };

        self.fetch_dividends(&symbol, start, end).await
    }

    async fn get_upcoming_dividends(
        &self,
        _context: &QuoteContext,
        instrument: ProviderInstrument,
    ) -> Result<Vec<UpcomingDividend>, MarketDataError> {
        let ProviderInstrument::EquitySymbol { symbol } = instrument else {
            return Err(MarketDataError::NotSupported {
                operation: "upcoming_dividends".to_string(),
                provider: self.id().to_string(),
            });
        };

        self.fetch_upcoming_dividends(&symbol).await
    }

    async fn search(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let mut last_error = None;

        for provider_query in yahoo_equity_search_queries(query) {
            match self.search_single(&provider_query).await {
                Ok(results) if !results.is_empty() => return Ok(results),
                Ok(_) => {}
                Err(e) => last_error = Some(e),
            }
        }

        if let Some(error) = last_error {
            Err(error)
        } else {
            Ok(vec![])
        }
    }

    async fn get_profile(&self, symbol: &str) -> Result<AssetProfile, MarketDataError> {
        debug!("[YAHOO] get_profile called for symbol: {}", symbol);

        // Try quoteSummary API first (richest data)
        match self.fetch_quote_summary_profile(symbol).await {
            Ok(profile) => {
                debug!("[YAHOO] quoteSummary succeeded for {}", symbol);
                return Ok(profile);
            }
            Err(e) => {
                debug!(
                    "quoteSummary failed for {}: {}, trying search fallback",
                    symbol, e
                );
            }
        }

        // Last resort: search-based profile
        debug!(
            "[YAHOO] Falling back to search-based profile for {}",
            symbol
        );
        let profile = self.fetch_search_profile(symbol).await?;
        debug!(
            "[YAHOO PROFILE FROM SEARCH] symbol={}, name={:?}, quote_type={:?}",
            symbol, profile.name, profile.quote_type
        );
        Ok(profile)
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Clean up fund names by removing common prefixes.
///
/// `None` when Yahoo has no name beyond the symbol itself, so that enrichment
/// keeps the asset's stored name instead of replacing it with the ticker.
fn format_name(
    long_name: Option<&str>,
    quote_type: &str,
    short_name: Option<&str>,
    symbol: &str,
) -> Option<String> {
    let mut name = long_name.unwrap_or("").to_string();

    if !name.is_empty() {
        let replacements = [
            ("&amp;", "&"),
            ("Amundi Index Solutions - ", ""),
            ("iShares ETF (CH) - ", ""),
            ("iShares III Public Limited Company - ", ""),
            ("iShares V PLC - ", ""),
            ("iShares VI Public Limited Company - ", ""),
            ("iShares VII PLC - ", ""),
            ("Multi Units Luxembourg - ", ""),
            ("VanEck ETFs N.V. - ", ""),
            ("Vaneck Vectors Ucits Etfs Plc - ", ""),
            ("Vanguard Funds Public Limited Company - ", ""),
            ("Vanguard Index Funds - ", ""),
            ("Xtrackers (IE) Plc - ", ""),
        ];

        for (from, to) in &replacements {
            name = name.replace(from, to);
        }
    }

    // Special handling for futures - strip date suffix
    if quote_type.to_uppercase() == "FUTURE" {
        if let Some(sn) = short_name {
            if let Some(base) = sn.len().checked_sub(7).and_then(|end| sn.get(..end)) {
                return Some(base.to_string());
            }
        }
    }

    // A blank or symbol-only candidate is no name; try the short name next.
    let is_name = |candidate: &str| {
        let trimmed = candidate.trim();
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(symbol.trim())
    };
    if is_name(&name) {
        return Some(name);
    }
    short_name.filter(|sn| is_name(sn)).map(str::to_string)
}

/// Convert snake_case sector to Title Case.
fn format_sector(sector: &str) -> String {
    sector
        .split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().chain(chars).collect(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn asset_allocation_json(top_holdings: &YahooTopHoldings) -> Option<String> {
    let positions = [
        ("stock", &top_holdings.stock_position),
        ("bond", &top_holdings.bond_position),
        ("cash", &top_holdings.cash_position),
        ("preferred", &top_holdings.preferred_position),
        ("convertible", &top_holdings.convertible_position),
        ("other", &top_holdings.other_position),
    ];

    let allocation: Vec<serde_json::Value> = positions
        .into_iter()
        .filter_map(|(name, detail)| allocation_position(name, detail.as_ref()))
        .collect();

    if allocation.is_empty() {
        None
    } else {
        serde_json::to_string(&allocation).ok()
    }
}

fn allocation_position(name: &str, detail: Option<&YahooPriceDetail>) -> Option<serde_json::Value> {
    let weight = detail?.raw?;
    if !weight.is_finite() || weight <= 0.0 {
        return None;
    }

    Some(serde_json::json!({
        "name": name,
        "weight": weight
    }))
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;
    use std::sync::Arc;

    fn daily_quote(utc: &str, close: Decimal) -> Quote {
        Quote::new(utc.parse().unwrap(), close, "USD".into(), "YAHOO".into())
    }

    fn equity(symbol: &str) -> InstrumentId {
        InstrumentId::Equity {
            ticker: Arc::from(symbol),
            mic: None,
        }
    }

    fn chart_block(kind: &str, zone: &str) -> yahoo::YQuoteBlock {
        yahoo::YQuoteBlock {
            meta: yahoo::YMetaData {
                instrument_type: kind.into(),
                exchange_timezone_name: zone.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn etf_history_recovers_only_a_completed_sessions_missing_close() {
        let mut chart = chart_block("ETF", "Europe/Berlin");
        let open: DateTime<Utc> = "2026-12-18T08:00:00Z".parse().unwrap();
        let day = open.date_naive();
        chart.timestamp = Some(vec![open.timestamp()]);
        chart.meta.currency = Some("EUR".into());
        chart.meta.regular_market_price = Some(13.038);
        let session = &mut chart.meta.current_trading_period.regular;
        session.start = open.timestamp() as u32;
        session.end = session.start + 8 * 3600 + 30 * 60;
        let end = session.end;
        chart.meta.regular_market_time = Some(end + 374);

        // Yahoo's quotes() skips bars with a null close, even in a one-day request.
        let align = |chart: &yahoo::YQuoteBlock, mut quotes: Vec<Quote>| {
            YahooProvider::align_equity_history(&mut quotes, &equity("WEBN.DE"), chart, day, day);
            quotes
        };
        let quotes = align(&chart, vec![]);
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].timestamp, open);
        assert_eq!(quotes[0].close, Decimal::new(13038, 3));
        assert_eq!(quotes[0].currency, "EUR");

        let valid = align(
            &chart,
            vec![daily_quote("2026-12-18T08:00:00Z", Decimal::TEN)],
        );
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].close, Decimal::TEN);

        for time in [None, Some(end - 1), Some(end + 86400)] {
            chart.meta.regular_market_time = time;
            assert!(align(&chart, vec![]).is_empty());
        }
        chart.meta.regular_market_time = Some(end + 374);
        chart.timestamp = None;
        assert!(align(&chart, vec![]).is_empty());
    }

    #[test]
    fn equity_history_uses_exchange_days_and_trims_adjacent_sessions() {
        // A Monday-only query returns both Monday and Tuesday opens in these markets.
        let monday = NaiveDate::from_ymd_opt(2026, 1, 12).unwrap();
        for (symbol, kind, zone, hour) in [
            ("BHP.AX", "EQUITY", "Australia/Sydney", 23),
            ("VAS.AX", "ETF", "Australia/Sydney", 23),
            ("^AXJO", "INDEX", "Australia/Sydney", 23),
            ("^AORD", "INDEX", "Australia/Sydney", 23),
            ("^NZ50", "INDEX", "Pacific/Auckland", 21),
            ("AIR.NZ", "EQUITY", "Pacific/Auckland", 21),
        ] {
            let mut quotes = vec![
                daily_quote(&format!("2026-01-11T{hour}:00:00Z"), Decimal::ONE),
                daily_quote(&format!("2026-01-12T{hour}:00:00Z"), Decimal::TEN),
            ];
            YahooProvider::align_equity_history(
                &mut quotes,
                &equity(symbol),
                &chart_block(kind, zone),
                monday,
                monday,
            );
            assert_eq!(quotes.len(), 1, "{symbol}");
            assert_eq!(quotes[0].timestamp.date_naive(), monday, "{symbol}");
            assert_eq!(quotes[0].close, Decimal::ONE, "{symbol}");
        }
    }

    #[test]
    fn equity_history_excludes_mondays_index_open_from_a_weekend_range() {
        // In July the NZX still opens on the previous UTC day, unlike the ASX.
        let friday = NaiveDate::from_ymd_opt(2026, 7, 3).unwrap();
        let sunday = NaiveDate::from_ymd_opt(2026, 7, 5).unwrap();
        let mut quotes = vec![
            daily_quote("2026-07-02T22:00:00Z", Decimal::ONE),
            daily_quote("2026-07-05T22:00:00Z", Decimal::TEN),
        ];
        YahooProvider::align_equity_history(
            &mut quotes,
            &equity("^NZ50"),
            &chart_block("INDEX", "Pacific/Auckland"),
            friday,
            sunday,
        );
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].timestamp.date_naive(), friday);
        assert_eq!(quotes[0].close, Decimal::ONE);
    }

    #[test]
    fn equity_history_uses_each_sessions_dst_offset_and_keeps_the_latest_bar() {
        let mut quotes = vec![
            daily_quote("2026-07-01T00:00:00Z", Decimal::ONE),
            daily_quote("2026-12-06T23:00:00Z", Decimal::ONE),
            daily_quote("2026-12-07T02:00:00Z", Decimal::TEN),
        ];
        let start = quotes[0].timestamp.date_naive();
        let end = quotes[2].timestamp.date_naive();
        YahooProvider::align_equity_history(
            &mut quotes,
            &equity("BHP.AX"),
            &chart_block("EQUITY", "Australia/Sydney"),
            start,
            end,
        );
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].timestamp.date_naive(), start);
        assert_eq!(quotes[1].timestamp.date_naive(), end);
        assert_eq!(quotes[1].close, Decimal::TEN);
    }

    #[test]
    fn equity_history_leaves_matching_utc_dates_unknown_zones_and_fx_untouched() {
        let fx = InstrumentId::Fx {
            base: "USD".into(),
            quote: "CAD".into(),
        };
        for (instrument, kind, zone, utc) in [
            (
                equity("AAPL"),
                "EQUITY",
                "America/New_York",
                "2026-01-12T14:30:00Z",
            ),
            (
                equity("^AXJO"),
                "INDEX",
                "Australia/Sydney",
                "2026-07-03T00:00:00Z",
            ),
            (
                equity("BHP.AX"),
                "EQUITY",
                "Unknown/Zone",
                "2026-01-11T23:00:00Z",
            ),
            (
                equity("CAD=X"),
                "CURRENCY",
                "Europe/London",
                "2026-07-14T23:00:00Z",
            ),
            (fx, "EQUITY", "Europe/London", "2026-07-14T23:00:00Z"),
        ] {
            let mut quotes = vec![daily_quote(utc, Decimal::ONE)];
            let original = quotes[0].timestamp;
            let day = original.date_naive();
            YahooProvider::align_equity_history(
                &mut quotes,
                &instrument,
                &chart_block(kind, zone),
                day,
                day,
            );
            assert_eq!(quotes[0].timestamp, original);
        }
    }

    /// `summaryProfile.country` is a display name, and `AssetProfile::country`
    /// documents an ISO 3166-1 alpha-2 code. The mapping is what makes that true.
    #[tokio::test]
    async fn profile_country_is_normalised_to_an_iso_code() {
        let provider = YahooProvider::new().await.unwrap();

        let mapped = |country: &str| {
            let json = format!(r#"{{"summaryProfile": {{"country": "{country}"}}}}"#);
            let result: YahooQuoteSummaryResult = serde_json::from_str(&json).unwrap();
            provider
                .map_quote_summary_to_profile("TEST", &result)
                .unwrap()
                .country
        };

        assert_eq!(mapped("United States").as_deref(), Some("US"));
        assert_eq!(mapped("Germany").as_deref(), Some("DE"));
        // A taxonomy spelling Yahoo does not use.
        assert_eq!(mapped("Russia").as_deref(), Some("RU"));
        // Unresolvable, so the raw value survives for the classifier to try.
        assert_eq!(mapped("Ivory Coast").as_deref(), Some("Ivory Coast"));
    }

    #[test]
    fn test_format_name() {
        // Test fund name cleanup
        assert_eq!(
            format_name(
                Some("iShares VII PLC - iShares Core S&P 500"),
                "ETF",
                None,
                "IVV"
            )
            .as_deref(),
            Some("iShares Core S&P 500")
        );

        // Test HTML entity replacement
        assert_eq!(
            format_name(Some("Apple Inc &amp; Co"), "EQUITY", None, "AAPL").as_deref(),
            Some("Apple Inc & Co")
        );

        // Test fallback to short_name
        assert_eq!(
            format_name(None, "EQUITY", Some("AAPL Inc"), "AAPL").as_deref(),
            Some("AAPL Inc")
        );

        // No name beyond the symbol: none, so enrichment keeps the stored name
        assert_eq!(format_name(None, "MUTUALFUND", None, "0P00036T6I.BO"), None);
        assert_eq!(
            format_name(Some(""), "MUTUALFUND", Some(""), "0P00036T6I.BO"),
            None
        );
        assert_eq!(
            format_name(None, "MUTUALFUND", Some("0P00036T6I.BO"), "0P00036T6I.BO"),
            None
        );
        assert_eq!(
            format_name(Some("0p00036t6i.bo "), "MUTUALFUND", None, "0P00036T6I.BO"),
            None
        );

        // An unusable long name falls back to a usable short name
        assert_eq!(
            format_name(Some("ACME"), "EQUITY", Some("Acme Inc"), "ACME").as_deref(),
            Some("Acme Inc")
        );
        assert_eq!(
            format_name(Some("  "), "EQUITY", Some("Acme Inc"), "ACME").as_deref(),
            Some("Acme Inc")
        );
    }

    /// Yahoo's quoteSummary for 0P00036T6I.BO (a WhiteOak Capital fund) has
    /// null names. Reporting the symbol as the name would let enrichment
    /// replace the name the user gave the asset.
    #[tokio::test]
    async fn profile_without_a_yahoo_name_has_no_name() {
        let provider = YahooProvider::new().await.unwrap();
        let json = r#"{"price": {"quoteType": "MUTUALFUND", "longName": null,
            "shortName": null, "currency": "INR", "exchange": "BSE"}}"#;
        let result: YahooQuoteSummaryResult = serde_json::from_str(json).unwrap();

        let profile = provider
            .map_quote_summary_to_profile("0P00036T6I.BO", &result)
            .unwrap();

        assert_eq!(profile.name, None);
        assert_eq!(profile.quote_type.as_deref(), Some("MUTUALFUND"));
    }

    #[test]
    fn test_format_name_future_non_ascii_short_name() {
        // 15 bytes, with byte 8 (seven from the end) inside the second 'é'
        assert_eq!(
            format_name(None, "FUTURE", Some("Café Déc 2024"), "KC=F").as_deref(),
            Some("Café Déc 2024")
        );
    }

    #[test]
    fn test_format_sector() {
        assert_eq!(format_sector("technology"), "Technology");
        assert_eq!(format_sector("basic_materials"), "Basic Materials");
        assert_eq!(format_sector("real_estate"), "Real Estate");
        assert_eq!(format_sector("consumer_cyclical"), "Consumer Cyclical");
    }

    #[test]
    fn test_asset_allocation_json() {
        let holdings = YahooTopHoldings {
            sector_weightings: Vec::new(),
            stock_position: Some(YahooPriceDetail { raw: Some(0.60) }),
            bond_position: Some(YahooPriceDetail { raw: Some(0.30) }),
            cash_position: Some(YahooPriceDetail { raw: Some(0.0) }),
            other_position: Some(YahooPriceDetail { raw: Some(0.10) }),
            preferred_position: None,
            convertible_position: None,
        };

        let json = asset_allocation_json(&holdings).unwrap();
        let allocation: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();

        assert_eq!(allocation.len(), 3);
        assert_eq!(allocation[0]["name"], "stock");
        assert_eq!(allocation[0]["weight"].as_f64(), Some(0.60));
        assert_eq!(allocation[1]["name"], "bond");
        assert_eq!(allocation[1]["weight"].as_f64(), Some(0.30));
        assert_eq!(allocation[2]["name"], "other");
        assert_eq!(allocation[2]["weight"].as_f64(), Some(0.10));
    }

    #[test]
    fn test_asset_allocation_json_preserves_leveraged_fractions() {
        // Yahoo raw values are fractions even when a position exceeds 100%.
        let holdings: YahooTopHoldings = serde_json::from_str(
            r#"{
                "stockPosition": {"raw": 0.6381, "fmt": "63.81%"},
                "bondPosition": {"raw": 1.157, "fmt": "115.70%"},
                "cashPosition": {"raw": -1.1242, "fmt": "-112.42%"},
                "otherPosition": {"raw": 0.32919997, "fmt": "32.92%"}
            }"#,
        )
        .unwrap();

        let allocation: serde_json::Value =
            serde_json::from_str(&asset_allocation_json(&holdings).unwrap()).unwrap();
        assert_eq!(
            allocation,
            serde_json::json!([
                {"name": "stock", "weight": 0.6381},
                {"name": "bond", "weight": 1.157},
                {"name": "other", "weight": 0.32919997}
            ])
        );
    }

    #[test]
    fn test_extract_symbol_equity() {
        let instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("AAPL"),
        };

        match &instrument {
            ProviderInstrument::EquitySymbol { symbol } => {
                assert_eq!(symbol.as_ref(), "AAPL");
            }
            _ => panic!("Expected EquitySymbol"),
        }
    }

    #[test]
    fn test_extract_symbol_crypto_pair() {
        let instrument = ProviderInstrument::CryptoPair {
            symbol: Arc::from("BTC"),
            market: Cow::Borrowed("USD"),
        };

        match &instrument {
            ProviderInstrument::CryptoPair { symbol, market } => {
                let formatted = format!("{}-{}", symbol, market);
                assert_eq!(formatted, "BTC-USD");
            }
            _ => panic!("Expected CryptoPair"),
        }
    }

    #[test]
    fn test_extract_symbol_fx_pair() {
        let instrument = ProviderInstrument::FxPair {
            from: Cow::Borrowed("EUR"),
            to: Cow::Borrowed("USD"),
        };

        match &instrument {
            ProviderInstrument::FxPair { from, to } => {
                let formatted = format!("{}{}=X", from, to);
                assert_eq!(formatted, "EURUSD=X");
            }
            _ => panic!("Expected FxPair"),
        }
    }

    #[test]
    fn test_capabilities() {
        let capabilities = ProviderCapabilities {
            instrument_kinds: &[
                InstrumentKind::Equity,
                InstrumentKind::Crypto,
                InstrumentKind::Fx,
                InstrumentKind::Option,
                InstrumentKind::Metal,
                InstrumentKind::Bond,
            ],
            coverage: Coverage::global_best_effort(),
            supports_latest: true,
            supports_historical: true,
            supports_search: true,
            supports_profile: true,
            supports_dividends: true,
            supports_upcoming_dividends: true,
        };

        assert!(capabilities
            .instrument_kinds
            .contains(&InstrumentKind::Equity));
        assert!(capabilities
            .instrument_kinds
            .contains(&InstrumentKind::Crypto));
        assert!(capabilities.instrument_kinds.contains(&InstrumentKind::Fx));
        assert!(capabilities
            .instrument_kinds
            .contains(&InstrumentKind::Option));
        assert!(capabilities
            .instrument_kinds
            .contains(&InstrumentKind::Metal));
        assert!(capabilities
            .instrument_kinds
            .contains(&InstrumentKind::Bond));
        assert!(capabilities.supports_latest);
        assert!(capabilities.supports_historical);
        assert!(capabilities.supports_search);
        assert!(capabilities.supports_profile);
        assert!(capabilities.supports_dividends);
        assert!(capabilities.supports_upcoming_dividends);
    }

    #[tokio::test]
    async fn test_capabilities_support_bond_instrument() {
        let provider = YahooProvider::new().await.unwrap();
        let bond = crate::models::InstrumentId::Bond {
            isin: Arc::from("AO28D.BA"),
        };
        assert!(provider.capabilities().supports_instrument(&bond));
    }

    #[tokio::test]
    async fn test_bond_quote_scales_percent_to_units() {
        let provider = YahooProvider::new().await.unwrap();

        // Yahoo quotes bonds as a percentage of par (82.69 = 82.69% of par);
        // Wealthfolio stores prices per nominal unit.
        let raw_bond = yahoo::Quote {
            timestamp: 1_796_838_431,
            open: 83.96,
            high: 84.15,
            low: 81.55,
            close: 82.69,
            adjclose: 82.69,
            volume: 5_496_031,
        };
        // Classification comes from the quote context: a Bond asset with a
        // YAHOO EquitySymbol override still scales as a bond.
        let bond_context = QuoteContext {
            instrument: crate::models::InstrumentId::Bond {
                isin: Arc::from("AO28D.BA"),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        let override_instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("AO28D.BA"),
        };
        assert!(YahooProvider::is_bond(&bond_context, &override_instrument));
        let bond_scale = YahooProvider::bond_price_scale(YahooProvider::is_bond(
            &bond_context,
            &override_instrument,
        ));
        let bond_quote = provider
            .yahoo_quote_to_quote(raw_bond, "USD".to_string(), bond_scale)
            .unwrap();
        let low = Decimal::from_f64_retain(0.82).unwrap();
        let high = Decimal::from_f64_retain(0.83).unwrap();
        assert!(bond_quote.close > low && bond_quote.close < high);

        // Equities keep Yahoo's raw price.
        let raw_equity = yahoo::Quote {
            timestamp: 1_796_838_431,
            open: 9_700.0,
            high: 9_800.0,
            low: 9_600.0,
            close: 9_680.0,
            adjclose: 9_680.0,
            volume: 142_501,
        };
        let equity_context = QuoteContext {
            instrument: crate::models::InstrumentId::Equity {
                ticker: Arc::from("NVDA"),
                mic: Some(Cow::Borrowed("XBUE")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        let equity_instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("NVDA.BA"),
        };
        assert!(!YahooProvider::is_bond(&equity_context, &equity_instrument));
        let equity_scale = YahooProvider::bond_price_scale(YahooProvider::is_bond(
            &equity_context,
            &equity_instrument,
        ));
        let equity_quote = provider
            .yahoo_quote_to_quote(raw_equity, "ARS".to_string(), equity_scale)
            .unwrap();
        assert_eq!(equity_quote.close, Decimal::from(9_680));
    }

    #[test]
    fn test_bond_miss_is_fallback_eligible_but_equity_miss_is_terminal() {
        use crate::errors::RetryClass;

        // A bond Yahoo does not list must not block failover to the next
        // provider (e.g. Börse Frankfurt): SymbolNotFound is terminal in
        // the registry, NoDataForRange is not.
        let bond_err = YahooProvider::bond_fallback_error(
            true,
            MarketDataError::SymbolNotFound("AO28D.BA".to_string()),
        );
        assert!(matches!(bond_err, MarketDataError::NoDataForRange));
        assert_eq!(bond_err.retry_class(), RetryClass::NextProvider);

        // Equity misses keep the terminal classification.
        let equity_err = YahooProvider::bond_fallback_error(
            false,
            MarketDataError::SymbolNotFound("NVDA.BA".to_string()),
        );
        assert!(matches!(equity_err, MarketDataError::SymbolNotFound(_)));
        assert_eq!(equity_err.retry_class(), RetryClass::Never);

        // Non-miss errors pass through untouched.
        let rate_limited = YahooProvider::bond_fallback_error(
            true,
            MarketDataError::RateLimited {
                provider: "YAHOO".to_string(),
            },
        );
        assert!(matches!(rate_limited, MarketDataError::RateLimited { .. }));
    }

    #[test]
    fn test_rate_limit() {
        let rate_limit = RateLimit {
            requests_per_minute: 2000,
            max_concurrency: 10,
            min_delay: Duration::from_millis(50),
        };

        assert_eq!(rate_limit.requests_per_minute, 2000);
        assert_eq!(rate_limit.max_concurrency, 10);
        assert_eq!(rate_limit.min_delay, Duration::from_millis(50));
    }

    #[test]
    fn test_parse_raw_search_payload_preserves_currency() {
        let payload = r#"{
          "quotes": [
            {
              "symbol": "VFEG.L",
              "exchange": "LSE",
              "quoteType": "ETF",
              "shortname": "Vanguard FTSE Emerging Markets UCITS ETF USD Accumulation",
              "longname": "Vanguard FTSE Emerging Markets UCITS ETF USD Accumulation",
              "score": 20001.0,
              "currency": "GBP"
            }
          ]
        }"#;

        let results = YahooProvider::parse_raw_search_payload(payload).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].symbol, "VFEG.L");
        assert_eq!(results[0].currency.as_deref(), Some("GBP"));
    }

    #[test]
    fn test_parse_raw_search_payload_uses_symbol_when_names_missing() {
        let payload = r#"{
          "quotes": [
            {
              "symbol": "BARC.L",
              "exchange": "LSE",
              "quoteType": "EQUITY"
            }
          ]
        }"#;

        let results = YahooProvider::parse_raw_search_payload(payload).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "BARC.L");
        assert_eq!(results[0].currency, None);
    }

    #[test]
    fn test_yahoo_search_queries_prefers_share_class_alias() {
        assert_eq!(
            yahoo_equity_search_queries("BRK.B"),
            vec!["BRK-B".to_string(), "BRK.B".to_string()]
        );
        assert_eq!(
            yahoo_equity_search_queries("SHOP.TO"),
            vec!["SHOP.TO".to_string()]
        );
        assert_eq!(
            yahoo_equity_search_queries("VOD.L"),
            vec!["VOD.L".to_string()]
        );
        assert_eq!(
            yahoo_equity_search_queries("AAPL"),
            vec!["AAPL".to_string()]
        );
        assert_eq!(
            yahoo_equity_search_queries("BAC.PB"),
            vec!["BAC.PB".to_string()]
        );
    }

    #[test]
    fn test_no_data_range_error_message_detection() {
        let provider = YahooProvider {
            connector: yahoo::YahooConnector::new().expect("Failed to initialize Yahoo connector"),
        };
        let err = yahoo::YahooError::FetchFailed(
            "yahoo! finance returned api error: YErrorMessage { code: Some(\"Bad Request\") description: Some(\"Data doesn't exist for startDate = 1747094400 endDate = 1750118399\") }"
                .to_string(),
        );

        let mapped = provider.convert_yahoo_error(err, "TEST");
        assert!(matches!(mapped, MarketDataError::NoDataForRange));
    }

    #[test]
    fn upcoming_dividend_pairs_only_dates_of_the_same_dividend() {
        let upcoming = |ex_date: &str, payment: &str| {
            let raw = |text: &str| {
                let date = text.parse::<chrono::NaiveDate>().unwrap();
                date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp()
            };
            let events = serde_json::json!({
                "exDividendDate": { "raw": raw(ex_date), "fmt": ex_date },
                "dividendDate": { "raw": raw(payment), "fmt": payment },
            });
            let dividend = upcoming_dividend(&serde_json::from_value(events).unwrap()).unwrap();
            (
                dividend.ex_date.to_string(),
                dividend.payment_date.map(|date| date.to_string()),
            )
        };
        assert_eq!(
            upcoming("2027-03-12", "2027-04-01"),
            ("2027-03-12".to_string(), Some("2027-04-01".to_string()))
        );
        assert_eq!(
            upcoming("2027-03-12", "2026-12-15"),
            ("2027-03-12".to_string(), None)
        );

        // Yahoo sends empty objects for a security that pays none.
        let none = serde_json::json!({ "exDividendDate": {}, "dividendDate": {} });
        assert_eq!(
            upcoming_dividend(&serde_json::from_value(none).unwrap()),
            None
        );
    }

    /// Parsing tests for the inline chart-error detection added to `fetch_dividends`.
    /// These replicate the JSON shapes Yahoo returns on HTTP 200 with application-level errors.
    mod fetch_dividends_error_detection {
        use super::*;

        // Mirrors the inline structs in fetch_dividends so we can drive them in tests.
        #[allow(dead_code)]
        #[derive(serde::Deserialize)]
        struct DivItem {
            amount: f64,
            date: i64,
        }
        #[allow(dead_code)]
        #[derive(serde::Deserialize)]
        struct Events {
            dividends: Option<std::collections::HashMap<String, DivItem>>,
        }
        #[allow(dead_code)]
        #[derive(serde::Deserialize)]
        struct ChartResult {
            events: Option<Events>,
        }
        #[derive(serde::Deserialize)]
        struct ChartError {
            code: String,
            description: Option<String>,
        }
        #[allow(dead_code)]
        #[derive(serde::Deserialize)]
        struct Chart {
            result: Option<Vec<ChartResult>>,
            error: Option<ChartError>,
        }
        #[derive(serde::Deserialize)]
        struct Root {
            chart: Option<Chart>,
        }

        fn classify(text: &str) -> Result<(), MarketDataError> {
            let parsed: Root = serde_json::from_str(text).unwrap();
            if let Some(e) = parsed.chart.as_ref().and_then(|c| c.error.as_ref()) {
                let code = e.code.to_ascii_lowercase();
                let description = e.description.as_deref().unwrap_or("");
                if description.contains("Data doesn't exist for startDate") {
                    return Err(MarketDataError::NoDataForRange);
                }
                if code.contains("not found") || code.contains("no data") {
                    return Err(MarketDataError::SymbolNotFound("SYM".to_string()));
                }
                let display = if description.is_empty() {
                    &e.code
                } else {
                    description
                };
                return Err(MarketDataError::ProviderError {
                    provider: "YAHOO".to_string(),
                    message: format!("chart error {}: {}", e.code, display),
                });
            }
            Ok(())
        }

        #[test]
        fn not_found_error_maps_to_symbol_not_found() {
            // Real Yahoo v8/finance/chart response for an invalid/delisted symbol
            let json = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
            assert!(matches!(
                classify(json),
                Err(MarketDataError::SymbolNotFound(_))
            ));
        }

        #[test]
        fn bad_request_date_range_maps_to_no_data_for_range() {
            // Real Yahoo v8/finance/chart response when the requested date range has no data
            let json = r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"Data doesn't exist for startDate = 1577836800, endDate = 1578009600"}}}"#;
            assert!(matches!(
                classify(json),
                Err(MarketDataError::NoDataForRange)
            ));
        }

        #[test]
        fn generic_chart_error_maps_to_provider_error() {
            let json = r#"{"chart":{"result":null,"error":{"code":"Unauthorized","description":"Invalid crumb"}}}"#;
            match classify(json) {
                Err(MarketDataError::ProviderError { message, .. }) => {
                    assert!(message.contains("Unauthorized"));
                }
                other => panic!("unexpected: {:?}", other),
            }
        }

        #[test]
        fn valid_result_with_no_dividends_returns_ok() {
            let json = r#"{"chart":{"result":[{"events":null}],"error":null}}"#;
            assert!(classify(json).is_ok());
        }
    }

    /// Yahoo states a London line's dividends in pence, like its prices. The
    /// chart's `meta.currency` is the only place it says so.
    mod parse_dividends {
        use super::*;

        #[test]
        fn keeps_the_chart_currency_on_each_dividend() {
            let json = r#"{"chart":{"result":[{"meta":{"currency":"GBp","symbol":"BP.L"},
                "events":{"dividends":{
                    "1739404800":{"amount":7.9967,"date":1739404800},
                    "1731542400":{"amount":7.877,"date":1731542400}}}}],"error":null}}"#;

            let dividends = parse_dividends_response("BP.L", json).unwrap();

            assert_eq!(
                dividends.iter().map(|d| d.date).collect::<Vec<_>>(),
                vec![1731542400, 1739404800]
            );
            assert_eq!(dividends[0].amount, 7.877);
            assert!(dividends
                .iter()
                .all(|d| d.currency.as_deref() == Some("GBp")));
        }

        #[test]
        fn leaves_the_currency_unknown_without_chart_meta() {
            let json = r#"{"chart":{"result":[{"events":{"dividends":{
                "1739404800":{"amount":0.25,"date":1739404800}}}}],"error":null}}"#;

            let dividends = parse_dividends_response("AAPL", json).unwrap();

            assert_eq!(dividends.len(), 1);
            assert_eq!(dividends[0].currency, None);
        }

        #[test]
        fn returns_nothing_for_a_chart_without_dividends() {
            let json =
                r#"{"chart":{"result":[{"meta":{"currency":"USD"},"events":null}],"error":null}}"#;
            assert!(parse_dividends_response("AAPL", json).unwrap().is_empty());

            let json = r#"{"chart":{"result":null,"error":null}}"#;
            assert!(parse_dividends_response("AAPL", json).unwrap().is_empty());
        }

        #[test]
        fn maps_a_not_found_chart_error() {
            let json = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
            assert!(matches!(
                parse_dividends_response("GONE.L", json),
                Err(MarketDataError::SymbolNotFound(_))
            ));
        }
    }
}
