//! Custom scraper provider — runtime dispatch to user-defined JSON/HTML sources.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use log::debug;
use rust_decimal::Decimal;

use crate::custom_provider::model::{
    expand_template, extract_html_text, extract_html_value, prepare_custom_provider_request,
    validate_url, PreparedCustomProviderRequest, TemplateContext, CUSTOM_PROVIDER_USER_AGENT,
    MAX_RESPONSE_BYTES,
};
use crate::custom_provider::service::{
    detect_html_locale, parse_csv_records, parse_number_string, resolve_csv_column,
};
use crate::custom_provider::store::CustomProviderRepository;
use crate::custom_provider::CustomProviderSource;
use crate::quotes::constants::DATA_SOURCE_CUSTOM_SCRAPER;
use crate::secrets::SecretStore;

use wealthfolio_market_data::errors::MarketDataError;
use wealthfolio_market_data::{
    Coverage, InstrumentKind, MarketDataProvider, ProviderCapabilities, ProviderInstrument,
    Quote as MarketQuote, QuoteContext, RateLimit,
};

/// Provider that dispatches to user-defined custom source configurations.
pub struct CustomScraperProvider {
    repo: Arc<dyn CustomProviderRepository>,
    secret_store: Arc<dyn SecretStore>,
    client: reqwest::Client,
}

impl CustomScraperProvider {
    pub fn new(
        repo: Arc<dyn CustomProviderRepository>,
        secret_store: Arc<dyn SecretStore>,
    ) -> Self {
        let client = wealthfolio_http::client_builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(5))
            .user_agent(CUSTOM_PROVIDER_USER_AGENT)
            .build()
            .expect("failed to build reqwest HTTP client");
        Self {
            repo,
            secret_store,
            client,
        }
    }

    fn template_identifiers(context: Option<&QuoteContext>) -> (Option<String>, Option<String>) {
        let isin = context.and_then(|ctx| {
            ctx.identifiers
                .isin
                .as_deref()
                .map(str::to_string)
                .or_else(|| match &ctx.instrument {
                    wealthfolio_market_data::InstrumentId::Bond { isin } => {
                        Some(isin.as_ref().to_string())
                    }
                    _ => None,
                })
        });
        let mic = context.and_then(|ctx| match &ctx.instrument {
            wealthfolio_market_data::InstrumentId::Equity { mic, .. } => {
                mic.as_ref().map(|mic| mic.as_ref().to_string())
            }
            _ => None,
        });
        (isin, mic)
    }

    /// Expand URL template variables using the shared template engine.
    #[cfg(test)]
    fn expand_url(
        url: &str,
        symbol: &str,
        context: Option<&QuoteContext>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> String {
        let (isin_owned, mic_owned) = Self::template_identifiers(context);

        let currency = context
            .and_then(|ctx| ctx.currency_hint.as_deref())
            .unwrap_or("USD");

        let tctx = TemplateContext {
            symbol,
            currency,
            isin: isin_owned.as_deref(),
            mic: mic_owned.as_deref(),
            from,
            to,
        };

        expand_template(url, &tctx).expect("test URL template should be valid")
    }

    fn source_has_identity_placeholder(source: &CustomProviderSource) -> bool {
        let has_identity =
            |template: &str| template.contains("{SYMBOL}") || template.contains("{ISIN}");
        has_identity(&source.url)
            || (matches!(source.method, crate::custom_provider::HttpMethod::Post)
                && source.body.as_deref().is_some_and(has_identity))
    }

    /// Fetch body from URL with simple 1-retry on 5xx/network errors.
    async fn fetch_body(
        &self,
        request: &PreparedCustomProviderRequest,
        client: &reqwest::Client,
    ) -> Result<String, MarketDataError> {
        let do_fetch = || request.request_builder(client).send();

        let response = match do_fetch().await {
            Ok(resp) if resp.status().is_server_error() => {
                debug!("CustomScraper: 5xx, retrying once");
                tokio::time::sleep(Duration::from_secs(1)).await;
                do_fetch().await.map_err(request_error)?
            }
            Ok(resp) => resp,
            Err(_e) => {
                debug!("CustomScraper: network error, retrying once");
                tokio::time::sleep(Duration::from_secs(1)).await;
                do_fetch().await.map_err(request_error)?
            }
        };

        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(MarketDataError::RateLimited {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
            });
        }
        if !response.status().is_success() {
            return Err(MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: format!("HTTP {}", response.status()),
            });
        }

        if let Some(len) = response.content_length() {
            if len > MAX_RESPONSE_BYTES as u64 {
                return Err(MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: format!(
                        "Response body too large ({} bytes, max {})",
                        len, MAX_RESPONSE_BYTES
                    ),
                });
            }
        }
        let body_bytes = crate::custom_provider::model::read_response_body(response)
            .await
            .map_err(request_error)?;
        if body_bytes.len() > MAX_RESPONSE_BYTES {
            return Err(MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: format!(
                    "Response body too large ({} bytes, max {})",
                    body_bytes.len(),
                    MAX_RESPONSE_BYTES
                ),
            });
        }
        String::from_utf8(body_bytes).map_err(|e| MarketDataError::ProviderError {
            provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
            message: format!("Response body is not valid UTF-8: {}", e),
        })
    }

    /// Load and execute a source config, returning a single quote.
    async fn fetch_from_source(
        &self,
        source: &CustomProviderSource,
        symbol: &str,
        currency_hint: Option<&str>,
        context: Option<&QuoteContext>,
    ) -> Result<MarketQuote, MarketDataError> {
        let quotes = self
            .fetch_from_source_with_dates(source, symbol, currency_hint, context, None, None)
            .await?;
        quotes
            .into_iter()
            .next()
            .ok_or_else(|| MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: format!("No quote extracted for symbol '{}'", symbol),
            })
    }

    async fn fetch_latest_from_historical_sources(
        &self,
        context: &QuoteContext,
        symbol: &str,
        currency_hint: Option<&str>,
    ) -> Result<MarketQuote, MarketDataError> {
        let sources = self.find_sources(context, "historical")?;
        let to = Utc::now();
        let from = to - chrono::Duration::days(90);
        let from_str = from.format("%Y-%m-%d").to_string();
        let to_str = to.format("%Y-%m-%d").to_string();

        let mut last_err = None;
        for source in &sources {
            let sym = Self::resolve_symbol(context, source, symbol);
            match self
                .fetch_from_source_with_dates(
                    source,
                    &sym,
                    currency_hint,
                    Some(context),
                    Some(&from_str),
                    Some(&to_str),
                )
                .await
            {
                Ok(quotes) => {
                    if let Some(quote) = quotes.into_iter().max_by_key(|q| q.timestamp) {
                        return Ok(quote);
                    }
                    last_err = Some((
                        source.provider_id.clone(),
                        MarketDataError::ProviderError {
                            provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                            message: format!("No historical quotes extracted for symbol '{}'", sym),
                        },
                    ));
                }
                Err(e) => {
                    log::debug!(
                        "CustomScraper [{}]: historical latest fallback failed for '{}': {}",
                        source.provider_id,
                        sym,
                        e
                    );
                    last_err = Some((source.provider_id.clone(), e));
                }
            }
        }

        let (pid, e) = last_err.unwrap_or_else(|| {
            (
                "unknown".to_string(),
                MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: "No historical providers found".to_string(),
                },
            )
        });
        Err(source_error(&pid, e))
    }

    /// Load and execute a source config, returning one or more quotes.
    async fn fetch_from_source_with_dates(
        &self,
        source: &CustomProviderSource,
        symbol: &str,
        currency_hint: Option<&str>,
        context: Option<&QuoteContext>,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<MarketQuote>, MarketDataError> {
        // Default price fallback — if URL is empty, return static price
        if source.url.is_empty() {
            if let Some(price) = source.default_price {
                let close = to_decimal(price);
                let currency = currency_hint.unwrap_or("USD").to_string();
                let src = format!("{}:{}", DATA_SOURCE_CUSTOM_SCRAPER, source.provider_id);
                return Ok(vec![MarketQuote::new(Utc::now(), close, currency, src)]);
            }
            return Err(MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: "No URL and no default_price configured".to_string(),
            });
        }

        let (isin, mic) = Self::template_identifiers(context);
        let tctx = TemplateContext {
            symbol,
            currency: currency_hint.unwrap_or("USD"),
            isin: isin.as_deref(),
            mic: mic.as_deref(),
            from,
            to,
        };

        let request = prepare_custom_provider_request(
            &source.method,
            &source.format,
            &source.url,
            source.headers.as_deref(),
            source.body.as_deref(),
            &tctx,
            |value| self.resolve_secret(value),
        )
        .map_err(|error| match error {
            crate::custom_provider::model::PrepareRequestError::Template(error) => {
                MarketDataError::ValidationFailed {
                    message: error.to_string(),
                }
            }
            crate::custom_provider::model::PrepareRequestError::Header(error) => error,
        })?;

        validate_url(&request.url).map_err(|e| MarketDataError::ProviderError {
            provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
            message: e.to_string(),
        })?;

        let public_client;
        let client = if source.public_only {
            public_client = crate::custom_provider::public_source::client(&request.url)
                .await
                .map_err(|error| MarketDataError::ValidationFailed {
                    message: error.to_string(),
                })?;
            &public_client
        } else {
            &self.client
        };
        let body = match self.fetch_body(&request, client).await {
            Ok(b) => b,
            Err(e) => {
                // Fall back to default_price on fetch failure
                if let Some(price) = source.default_price {
                    let close = to_decimal(price);
                    let currency = currency_hint.unwrap_or("USD").to_string();
                    let src = format!("{}:{}", DATA_SOURCE_CUSTOM_SCRAPER, source.provider_id);
                    return Ok(vec![MarketQuote::new(Utc::now(), close, currency, src)]);
                }
                if source.public_only && matches!(e, MarketDataError::Network(_)) {
                    return Err(MarketDataError::ProviderError {
                        provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                        message: "Public feed request failed".into(),
                    });
                }
                return Err(e);
            }
        };

        let currency = resolve_currency(source, &body, &tctx)?;

        // Auto-detect locale from HTML lang if not explicitly set
        let locale = source.locale.as_deref().map(|s| s.to_string()).or_else(|| {
            if matches!(source.format.as_str(), "html" | "html_table") {
                detect_html_locale(&body)
            } else {
                None
            }
        });
        let locale_ref = locale.as_deref();

        match source.format.as_str() {
            "html_table" => {
                let rows = extract_table_rows(&body, source, locale_ref);
                if rows.is_empty() {
                    return Err(MarketDataError::ProviderError {
                        provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                        message: format!(
                            "No rows extracted from HTML table for symbol '{}'",
                            symbol
                        ),
                    });
                }
                Ok(rows_to_quotes(rows, source, &currency))
            }
            "csv" => {
                let rows = extract_csv_rows(&body, source, locale_ref);
                if rows.is_empty() {
                    return Err(MarketDataError::ProviderError {
                        provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                        message: format!("No rows extracted from CSV for symbol '{}'", symbol),
                    });
                }
                Ok(rows_to_quotes(rows, source, &currency))
            }
            "json" => {
                let rows = extract_json_rows(&body, source, &tctx, locale_ref)?;
                if rows.is_empty() {
                    return Err(MarketDataError::ProviderError {
                        provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                        message: format!(
                            "Could not extract price from path '{}' for symbol '{}'",
                            source.price_path, symbol
                        ),
                    });
                }
                Ok(rows_to_quotes(rows, source, &currency))
            }
            "html" => {
                let price =
                    extract_html_value(&body, &source.price_path, locale_ref).ok_or_else(|| {
                        MarketDataError::ProviderError {
                            provider: format!(
                                "{}:{}",
                                DATA_SOURCE_CUSTOM_SCRAPER, source.provider_id
                            ),
                            message: format!(
                                "Could not extract price using CSS selector '{}' for symbol '{}'",
                                source.price_path, symbol
                            ),
                        }
                    })?;

                let close = apply_factor_invert(price, source);
                let high = source
                    .high_path
                    .as_ref()
                    .and_then(|p| extract_html_value(&body, p, locale_ref))
                    .map(|v| apply_factor_invert(v, source));
                let low = source
                    .low_path
                    .as_ref()
                    .and_then(|p| extract_html_value(&body, p, locale_ref))
                    .map(|v| apply_factor_invert(v, source));
                let volume = source
                    .volume_path
                    .as_ref()
                    .and_then(|p| extract_html_value(&body, p, locale_ref));

                let timestamp = source
                    .date_path
                    .as_deref()
                    .and_then(|selector| extract_html_text(&body, selector))
                    .and_then(|date| {
                        parse_date_in_timezone(
                            &date,
                            source.date_format.as_deref(),
                            source.date_timezone.as_deref(),
                        )
                    })
                    .and_then(|date| {
                        // Quote IDs and storage days use the UTC calendar date.
                        let start = date.and_hms_opt(0, 0, 0)?.and_utc();
                        let end = date.and_hms_opt(23, 59, 59)?.and_utc();
                        let timestamp = parse_date_to_utc(date, source.date_timezone.as_deref())
                            .or_else(|| parse_date_to_utc(date, None))?;
                        Some(timestamp.clamp(start, end))
                    })
                    .unwrap_or_else(Utc::now);
                let src = format!("{}:{}", DATA_SOURCE_CUSTOM_SCRAPER, source.provider_id);
                let mut quote = MarketQuote::new(timestamp, to_decimal(close), currency, src);
                quote.high = high.map(to_decimal);
                quote.low = low.map(to_decimal);
                quote.volume = volume.map(to_decimal);
                Ok(vec![quote])
            }
            _ => Err(MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: format!("Unsupported format: {}", source.format),
            }),
        }
    }

    /// Resolve __SECRET__ placeholders in header values.
    fn resolve_secret(&self, val: &str) -> Result<String, MarketDataError> {
        if let Some(key) = val.strip_prefix(crate::custom_provider::model::SECRET_REFERENCE_PREFIX)
        {
            self.secret_store
                .get_secret(key)
                .ok()
                .flatten()
                .ok_or_else(|| MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: format!("Secret '{}' not found", key),
                })
        } else {
            Ok(val.to_string())
        }
    }
}

#[async_trait]
impl MarketDataProvider for CustomScraperProvider {
    fn id(&self) -> &'static str {
        DATA_SOURCE_CUSTOM_SCRAPER
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            instrument_kinds: &[
                InstrumentKind::Equity,
                InstrumentKind::Crypto,
                InstrumentKind::Fx,
                InstrumentKind::Metal,
                InstrumentKind::Bond,
                InstrumentKind::Option,
            ],
            coverage: Coverage::global_best_effort(),
            supports_latest: true,
            supports_historical: true,
            supports_search: false,
            supports_profile: false,
            supports_dividends: false,
            supports_upcoming_dividends: false,
        }
    }

    fn rate_limit(&self) -> RateLimit {
        RateLimit {
            requests_per_minute: 30,
            max_concurrency: 2,
            min_delay: Duration::from_millis(500),
        }
    }

    async fn get_latest_quote(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
    ) -> Result<MarketQuote, MarketDataError> {
        let symbol = match &instrument {
            ProviderInstrument::EquitySymbol { symbol } => symbol.to_string(),
            _ => {
                return Err(MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: "Unexpected instrument type".to_string(),
                })
            }
        };

        let currency_hint = context.currency_hint.as_deref();

        let sources = self.find_sources(context, "latest").ok();
        let mut last_err = None;
        if let Some(sources) = sources {
            for source in &sources {
                let sym = Self::resolve_symbol(context, source, &symbol);
                match self
                    .fetch_from_source(source, &sym, currency_hint, Some(context))
                    .await
                {
                    Ok(quote) => return Ok(quote),
                    Err(e) => {
                        log::debug!(
                            "CustomScraper [{}]: failed for symbol '{}': {}",
                            source.provider_id,
                            sym,
                            e
                        );
                        last_err = Some((source.provider_id.clone(), e));
                    }
                }
            }
        }

        match self
            .fetch_latest_from_historical_sources(context, &symbol, currency_hint)
            .await
        {
            Ok(quote) => Ok(quote),
            Err(error @ MarketDataError::RateLimited { .. }) => Err(error),
            Err(error @ MarketDataError::Timeout { .. })
                if !matches!(last_err, Some((_, MarketDataError::RateLimited { .. }))) =>
            {
                Err(error)
            }
            Err(historical_err) => {
                let Some((pid, e)) = last_err else {
                    return Err(historical_err);
                };
                log::debug!(
                    "CustomScraper: latest source failed and historical fallback also failed: {}",
                    historical_err
                );
                Err(source_error(&pid, e))
            }
        }
    }

    async fn get_historical_quotes(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<MarketQuote>, MarketDataError> {
        let symbol = match &instrument {
            ProviderInstrument::EquitySymbol { symbol } => symbol.to_string(),
            _ => {
                return Err(MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: "Unexpected instrument type".to_string(),
                })
            }
        };

        // Try historical sources first, fall back to latest
        let historical_sources = self.find_sources(context, "historical").ok();
        let currency_hint = context.currency_hint.as_deref();

        if let Some(sources) = historical_sources {
            let from_str = start.format("%Y-%m-%d").to_string();
            let to_str = end.format("%Y-%m-%d").to_string();
            let mut last_err = None;
            for source in &sources {
                let sym = Self::resolve_symbol(context, source, &symbol);
                match self
                    .fetch_from_source_with_dates(
                        source,
                        &sym,
                        currency_hint,
                        Some(context),
                        Some(&from_str),
                        Some(&to_str),
                    )
                    .await
                {
                    Ok(quotes) => return Ok(quotes),
                    Err(e) => {
                        log::debug!(
                            "CustomScraper [{}]: historical failed for '{}': {}",
                            source.provider_id,
                            sym,
                            e
                        );
                        last_err = Some((source.provider_id.clone(), e));
                    }
                }
            }
            if let Some((pid, e)) = last_err {
                return Err(source_error(&pid, e));
            }
        }

        // Fall back to latest sources — returns a single-element vec
        let latest_sources = self.find_sources(context, "latest")?;
        let mut last_err = None;
        for source in &latest_sources {
            let sym = Self::resolve_symbol(context, source, &symbol);
            match self
                .fetch_from_source(source, &sym, currency_hint, Some(context))
                .await
            {
                Ok(quote) => return Ok(vec![quote]),
                Err(e) => {
                    log::debug!(
                        "CustomScraper [{}]: latest fallback failed for '{}': {}",
                        source.provider_id,
                        sym,
                        e
                    );
                    last_err = Some((source.provider_id.clone(), e));
                }
            }
        }

        let (pid, e) = last_err.unwrap_or_else(|| {
            (
                "unknown".to_string(),
                MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: "No providers found".to_string(),
                },
            )
        });
        Err(source_error(&pid, e))
    }
}

impl CustomScraperProvider {
    /// Find candidate sources for the given kind.
    /// If the security is assigned to a custom provider, returns that provider's source.
    /// Otherwise, returns sources from enabled custom providers that allow fallback use and
    /// whose URL or body contains an identity placeholder (general-purpose sources that work
    /// like built-in providers).
    fn find_sources(
        &self,
        context: &QuoteContext,
        kind: &str,
    ) -> Result<Vec<CustomProviderSource>, MarketDataError> {
        // Assigned provider — use it directly. A leftover code under another chosen
        // provider is ignored, so only fallback providers can serve that security.
        if let Some(code) = context.assigned_custom_provider() {
            let source = self
                .repo
                .get_source_by_kind(code, kind)
                .map_err(|e| MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: format!("Failed to load source config: {}", e),
                })?
                // The repository returns nothing for disabled or deleted providers too.
                .ok_or_else(|| MarketDataError::ProviderError {
                    provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                    message: format!(
                        "Custom provider '{}' is disabled, deleted, or has no '{}' source",
                        code, kind
                    ),
                })?;
            return Ok(vec![source]);
        }

        // No explicit code — collect general-purpose sources whose URL or body contains an
        // identity placeholder from enabled fallback providers, tried in priority order.
        let providers = self
            .repo
            .get_all()
            .map_err(|e| MarketDataError::ProviderError {
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
                message: format!("Failed to list custom providers: {}", e),
            })?;

        let sources: Vec<CustomProviderSource> = providers
            .into_iter()
            .filter(|p| p.enabled && p.use_as_fallback)
            .flat_map(|p| p.sources.into_iter().filter(|s| s.kind == kind))
            .filter(Self::source_has_identity_placeholder)
            .collect();

        if sources.is_empty() {
            return Err(MarketDataError::NotSupported {
                operation: format!("{} quotes", kind),
                provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
            });
        }

        Ok(sources)
    }

    /// Resolve the symbol for a specific custom provider source.
    /// Checks overrides keyed as `CUSTOM:<provider_id>` first, then falls back to the default symbol.
    fn resolve_symbol(
        context: &QuoteContext,
        source: &CustomProviderSource,
        default_symbol: &str,
    ) -> String {
        let override_key = format!("CUSTOM:{}", source.provider_id);
        if let Some(overrides) = &context.overrides {
            if let Some(instrument) = overrides.get(&override_key) {
                return instrument.to_symbol_string();
            }
        }
        default_symbol.to_string()
    }
}

// ─── Extracted row type ──────────────────────────────────────────────────────

struct ExtractedRow {
    date: Option<NaiveDate>,
    close: f64,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    volume: Option<f64>,
}

// ─── Conversion helpers ──────────────────────────────────────────────────────

fn to_decimal(v: f64) -> Decimal {
    Decimal::try_from(v)
        .or_else(|_| Decimal::from_f64_retain(v).ok_or(()))
        .unwrap_or_default()
}

fn request_error(error: reqwest::Error) -> MarketDataError {
    if error.is_timeout() {
        MarketDataError::Timeout {
            provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
        }
    } else {
        MarketDataError::Network(error)
    }
}

/// Keep throttling and timeouts typed so the registry can apply the right cooldown.
fn source_error(id: &str, error: MarketDataError) -> MarketDataError {
    let message = match error {
        MarketDataError::RateLimited { .. } | MarketDataError::Timeout { .. } => return error,
        MarketDataError::ProviderError { message, .. } => message,
        other => other.to_string(),
    };
    MarketDataError::ProviderError {
        provider: DATA_SOURCE_CUSTOM_SCRAPER.to_string(),
        message: format!("[{id}] {message}"),
    }
}

fn apply_factor_invert(mut price: f64, source: &CustomProviderSource) -> f64 {
    if let Some(factor) = source.factor {
        price *= factor;
    }
    if source.invert == Some(true) && price != 0.0 {
        price = 1.0 / price;
    }
    price
}

fn resolve_currency(
    source: &CustomProviderSource,
    body: &str,
    tctx: &TemplateContext<'_>,
) -> Result<String, MarketDataError> {
    if source.format == "json" {
        let extracted = source
            .currency_path
            .as_ref()
            .map(|cp| {
                expand_template(cp, tctx).map_err(|error| MarketDataError::ValidationFailed {
                    message: error.to_string(),
                })
            })
            .transpose()?
            .and_then(|cp| extract_json_string(body, &cp));
        Ok(extracted.unwrap_or_else(|| tctx.currency.to_string()))
    } else {
        Ok(tctx.currency.to_string())
    }
}

fn rows_to_quotes(
    rows: Vec<ExtractedRow>,
    source: &CustomProviderSource,
    currency: &str,
) -> Vec<MarketQuote> {
    rows.into_iter()
        .map(|row| {
            let close = apply_factor_invert(row.close, source);
            let ts = row
                .date
                .and_then(|d| parse_date_to_utc(d, source.date_timezone.as_deref()))
                .unwrap_or_else(|| {
                    debug!(
                        "CustomScraper [{}]: date missing or failed to convert to UTC, defaulting to now",
                        source.provider_id
                    );
                    Utc::now()
                });

            let src = format!("{}:{}", DATA_SOURCE_CUSTOM_SCRAPER, source.provider_id);
            let mut quote = MarketQuote::new(ts, to_decimal(close), currency.to_string(), src);
            quote.open = row.open.map(|v| to_decimal(apply_factor_invert(v, source)));
            quote.high = row.high.map(|v| to_decimal(apply_factor_invert(v, source)));
            quote.low = row.low.map(|v| to_decimal(apply_factor_invert(v, source)));
            quote.volume = row.volume.map(to_decimal);
            quote
        })
        .collect()
}

/// Convert a NaiveDate to DateTime<Utc>, optionally applying a timezone.
fn parse_date_to_utc(date: NaiveDate, tz_name: Option<&str>) -> Option<DateTime<Utc>> {
    let noon = date.and_hms_opt(12, 0, 0)?;
    if let Some(tz_str) = tz_name {
        if let Ok(tz) = tz_str.parse::<chrono_tz::Tz>() {
            return tz
                .from_local_datetime(&noon)
                .single()
                .map(|dt| dt.with_timezone(&Utc));
        }
    }
    Some(DateTime::<Utc>::from_naive_utc_and_offset(noon, Utc))
}

// ─── Date parsing ────────────────────────────────────────────────────────────

const COMMON_DATE_FORMATS: &[&str] = &[
    "%Y-%m-%d",
    "%d/%m/%Y",
    "%m/%d/%Y",
    "%d.%m.%Y",
    "%d-%m-%Y",
    "%B %d, %Y",
    "%A, %B %d, %Y",
    "%b %d, %Y",
    "%a, %b %d, %Y",
    "%d %b %Y",
    "%d %B %Y",
];

const COMMON_DATETIME_FORMATS: &[&str] = &[
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%d %H:%M:%S",
];

/// Parse the calendar date reported by a custom provider.
///
/// An epoch timestamp is an instant, so its calendar date is read in the source's date
/// timezone when one is set. Exactly midnight UTC is a plain date and is kept as is.
pub fn parse_date_in_timezone(
    s: &str,
    explicit_format: Option<&str>,
    tz_name: Option<&str>,
) -> Option<NaiveDate> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(fmt) = explicit_format {
        return NaiveDate::parse_from_str(s, fmt).ok();
    }
    // Try compact calendar dates before interpreting eight digits as Unix seconds.
    if s.len() == 8 && s.bytes().all(|byte| byte.is_ascii_digit()) {
        if let Ok(date) = NaiveDate::parse_from_str(s, "%Y%m%d") {
            return Some(date);
        }
    }
    if let Ok(n) = s.parse::<i64>() {
        return parse_numeric_date(n, tz_name);
    }
    // ISO 8601 / RFC 3339 datetime with timezone (e.g. "2026-03-30T12:00:00Z", "...+00:00").
    // Use the local date from the offset so later date_timezone handling stays consistent
    // with how bare dates are interpreted downstream.
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.date_naive());
    }
    for fmt in COMMON_DATETIME_FORMATS {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(dt.date());
        }
    }
    for fmt in COMMON_DATE_FORMATS {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return Some(d);
        }
    }
    None
}

fn parse_numeric_date(n: i64, tz_name: Option<&str>) -> Option<NaiveDate> {
    // Excel/Lotus day serial: days since 1899-12-30 (accounts for the 1900 leap-year bug).
    // Values below 100_000 cover years 1900–2173, which excludes plausible unix-second
    // price timestamps (Jan 1970 + 100_000 s = Jan 2 1970, never a real quote date).
    if (1..100_000).contains(&n) {
        let base = NaiveDate::from_ymd_opt(1899, 12, 30)?;
        return base.checked_add_signed(chrono::Duration::days(n));
    }
    let secs = if n > 9_999_999_999 { n / 1000 } else { n };
    let instant = DateTime::from_timestamp(secs, 0)?;
    // Daily feeds often write a plain date as midnight UTC. Reading it in a timezone
    // behind UTC would move it to the day before.
    if secs % 86_400 == 0 {
        return Some(instant.date_naive());
    }
    match tz_name.and_then(|name| name.parse::<chrono_tz::Tz>().ok()) {
        Some(tz) => Some(instant.with_timezone(&tz).date_naive()),
        None => Some(instant.date_naive()),
    }
}

/// Extract text from a table cell, preferring the first child element's text
/// to avoid concatenating multiple responsive variants (e.g., full and abbreviated dates).
fn extract_first_text_content(el: scraper::ElementRef) -> String {
    // If the cell has child elements, use the first one's text
    let child_sel = scraper::Selector::parse("*").expect("valid CSS selector '*'");
    if let Some(first_child) = el.select(&child_sel).next() {
        let text = first_child.text().collect::<String>();
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    // Fall back to direct text content
    el.text().collect::<String>().trim().to_string()
}

// ─── HTML table multi-row extraction ─────────────────────────────────────────

fn extract_table_rows(
    body: &str,
    source: &CustomProviderSource,
    locale: Option<&str>,
) -> Vec<ExtractedRow> {
    let document = scraper::Html::parse_document(body);
    let table_sel = match scraper::Selector::parse("table") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let tr_sel = scraper::Selector::parse("tr").expect("valid CSS selector 'tr'");
    let td_sel = scraper::Selector::parse("td").expect("valid CSS selector 'td'");

    let (table_idx, close_col) = match parse_table_col_path(&source.price_path) {
        Some(v) => v,
        None => return Vec::new(),
    };
    let date_col = source
        .date_path
        .as_ref()
        .and_then(|p| parse_table_col_path(p))
        .map(|(_, c)| c);
    let open_col = source
        .open_path
        .as_ref()
        .and_then(|p| parse_table_col_path(p))
        .map(|(_, c)| c);
    let high_col = source
        .high_path
        .as_ref()
        .and_then(|p| parse_table_col_path(p))
        .map(|(_, c)| c);
    let low_col = source
        .low_path
        .as_ref()
        .and_then(|p| parse_table_col_path(p))
        .map(|(_, c)| c);
    let volume_col = source
        .volume_path
        .as_ref()
        .and_then(|p| parse_table_col_path(p))
        .map(|(_, c)| c);

    let table_el = match document.select(&table_sel).nth(table_idx) {
        Some(t) => t,
        None => return Vec::new(),
    };

    let date_fmt = source.date_format.as_deref();
    let date_tz = source.date_timezone.as_deref();
    let mut rows = Vec::new();

    for tr in table_el.select(&tr_sel) {
        let cells: Vec<String> = tr
            .select(&td_sel)
            .map(|el| extract_first_text_content(el))
            .collect();
        if cells.is_empty() || close_col >= cells.len() {
            continue;
        }

        let close = match parse_number_string(&cells[close_col], locale) {
            Some(v) => v,
            None => continue,
        };

        let date = date_col
            .and_then(|c| cells.get(c))
            .and_then(|s| parse_date_in_timezone(s, date_fmt, date_tz));
        let open = open_col
            .and_then(|c| cells.get(c))
            .and_then(|s| parse_number_string(s, locale));
        let high = high_col
            .and_then(|c| cells.get(c))
            .and_then(|s| parse_number_string(s, locale));
        let low = low_col
            .and_then(|c| cells.get(c))
            .and_then(|s| parse_number_string(s, locale));
        let volume = volume_col
            .and_then(|c| cells.get(c))
            .and_then(|s| parse_number_string(s, locale));

        rows.push(ExtractedRow {
            date,
            close,
            open,
            high,
            low,
            volume,
        });
    }

    rows
}

/// Parse a "table_idx:col_idx" path.
fn parse_table_col_path(path: &str) -> Option<(usize, usize)> {
    let parts: Vec<&str> = path.split(':').collect();
    if parts.len() != 2 {
        return None;
    }
    Some((parts[0].parse().ok()?, parts[1].parse().ok()?))
}

// ─── CSV multi-row extraction ────────────────────────────────────────────────

fn extract_csv_rows(
    body: &str,
    source: &CustomProviderSource,
    locale: Option<&str>,
) -> Vec<ExtractedRow> {
    let records = match parse_csv_records(body) {
        Some(r) => r,
        None => return Vec::new(),
    };
    if records.len() < 2 {
        return Vec::new();
    }

    let headers = &records[0];
    let close_col = match resolve_csv_column(headers, &source.price_path) {
        Some(c) => c,
        None => return Vec::new(),
    };
    let date_col = source
        .date_path
        .as_ref()
        .and_then(|p| resolve_csv_column(headers, p));
    let open_col = source
        .open_path
        .as_ref()
        .and_then(|p| resolve_csv_column(headers, p));
    let high_col = source
        .high_path
        .as_ref()
        .and_then(|p| resolve_csv_column(headers, p));
    let low_col = source
        .low_path
        .as_ref()
        .and_then(|p| resolve_csv_column(headers, p));
    let volume_col = source
        .volume_path
        .as_ref()
        .and_then(|p| resolve_csv_column(headers, p));

    let date_fmt = source.date_format.as_deref();
    let date_tz = source.date_timezone.as_deref();

    records[1..]
        .iter()
        .filter_map(|row| {
            let close = row
                .get(close_col)
                .and_then(|s| parse_number_string(s, locale))?;
            let date = date_col
                .and_then(|c| row.get(c))
                .and_then(|s| parse_date_in_timezone(s, date_fmt, date_tz));
            let open = open_col
                .and_then(|c| row.get(c))
                .and_then(|s| parse_number_string(s, locale));
            let high = high_col
                .and_then(|c| row.get(c))
                .and_then(|s| parse_number_string(s, locale));
            let low = low_col
                .and_then(|c| row.get(c))
                .and_then(|s| parse_number_string(s, locale));
            let volume = volume_col
                .and_then(|c| row.get(c))
                .and_then(|s| parse_number_string(s, locale));

            Some(ExtractedRow {
                date,
                close,
                open,
                high,
                low,
                volume,
            })
        })
        .collect()
}

// ─── JSON multi-row extraction ───────────────────────────────────────────────

fn extract_json_rows(
    body: &str,
    source: &CustomProviderSource,
    tctx: &TemplateContext<'_>,
    locale: Option<&str>,
) -> Result<Vec<ExtractedRow>, MarketDataError> {
    use jsonpath_rust::JsonPathQuery;

    let json: serde_json::Value = match serde_json::from_str(body) {
        Ok(j) => j,
        Err(_) => return Ok(Vec::new()),
    };

    let expand_path = |p: &str| {
        expand_template(p, tctx).map_err(|error| MarketDataError::ValidationFailed {
            message: error.to_string(),
        })
    };

    const MAX_JSON_ROWS: usize = 10_000;

    let price_path = expand_path(&source.price_path)?;
    let prices: Vec<serde_json::Value> = match json.clone().path(&price_path) {
        Ok(serde_json::Value::Array(arr)) => arr.into_iter().take(MAX_JSON_ROWS).collect(),
        Ok(val) => vec![val],
        Err(_) => return Ok(Vec::new()),
    };

    let dates: Vec<Option<String>> = source
        .date_path
        .as_ref()
        .map(|dp| {
            let dp = expand_path(dp)?;
            Ok::<Vec<Option<String>>, MarketDataError>(
                json.clone()
                    .path(&dp)
                    .ok()
                    .map(|v| match v {
                        serde_json::Value::Array(arr) => {
                            arr.into_iter().map(|v| json_val_to_string(&v)).collect()
                        }
                        other => vec![json_val_to_string(&other)],
                    })
                    .unwrap_or_default(),
            )
        })
        .transpose()?
        .unwrap_or_default();

    let open_path = source.open_path.as_deref().map(expand_path).transpose()?;
    let high_path = source.high_path.as_deref().map(expand_path).transpose()?;
    let low_path = source.low_path.as_deref().map(expand_path).transpose()?;
    let volume_path = source.volume_path.as_deref().map(expand_path).transpose()?;
    let opens = extract_json_f64_array(&json, open_path.as_deref(), locale);
    let highs = extract_json_f64_array(&json, high_path.as_deref(), locale);
    let lows = extract_json_f64_array(&json, low_path.as_deref(), locale);
    let volumes = extract_json_f64_array(&json, volume_path.as_deref(), locale);

    let date_fmt = source.date_format.as_deref();
    let date_tz = source.date_timezone.as_deref();

    debug!(
        "extract_json_rows: {} prices, {} dates, {} volumes (pricePath={}, datePath={:?})",
        prices.len(),
        dates.len(),
        volumes.len(),
        source.price_path,
        source.date_path,
    );

    Ok(prices
        .into_iter()
        .enumerate()
        .filter_map(|(i, val)| {
            let close = json_val_to_f64(&val, locale)?;
            let date = dates
                .get(i)
                .and_then(|s| s.as_ref())
                .and_then(|s| parse_date_in_timezone(s, date_fmt, date_tz));
            Some(ExtractedRow {
                date,
                close,
                open: opens.get(i).copied().flatten(),
                high: highs.get(i).copied().flatten(),
                low: lows.get(i).copied().flatten(),
                volume: volumes.get(i).copied().flatten(),
            })
        })
        .collect::<Vec<_>>())
}

fn extract_json_f64_array(
    json: &serde_json::Value,
    path: Option<&str>,
    locale: Option<&str>,
) -> Vec<Option<f64>> {
    use jsonpath_rust::JsonPathQuery;
    let Some(path) = path else {
        return Vec::new();
    };
    match json.clone().path(path) {
        Ok(serde_json::Value::Array(arr)) => arr
            .into_iter()
            .map(|v| json_val_to_f64(&v, locale))
            .collect(),
        Ok(val) => vec![json_val_to_f64(&val, locale)],
        Err(_) => Vec::new(),
    }
}

fn json_val_to_f64(val: &serde_json::Value, locale: Option<&str>) -> Option<f64> {
    match val {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => parse_number_string(s, locale),
        _ => None,
    }
}

fn json_val_to_string(val: &serde_json::Value) -> Option<String> {
    match val {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Null => None,
        other => Some(other.to_string()),
    }
}

// ─── Extraction helpers ──────────────────────────────────────────────────────

fn extract_json_string(body: &str, path: &str) -> Option<String> {
    use jsonpath_rust::JsonPathQuery;
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let result = json.path(path).ok()?;
    let first = match &result {
        serde_json::Value::Array(arr) => arr.first()?,
        other => other,
    };
    match first {
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

// extract_html_value imported from crate::custom_provider::model
// parse_number_string imported from crate::custom_provider::service

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_provider::model::HttpMethod;
    use std::borrow::Cow;
    use std::sync::Arc;
    use wealthfolio_market_data::{InstrumentId, ProviderOverrides, QuoteIdentifiers};

    fn parse_date(s: &str, explicit_format: Option<&str>) -> Option<NaiveDate> {
        parse_date_in_timezone(s, explicit_format, None)
    }

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn json_source(price_path: &str) -> CustomProviderSource {
        CustomProviderSource {
            id: "test:historical".to_string(),
            provider_id: "test".to_string(),
            kind: "historical".to_string(),
            format: "json".to_string(),
            url: "https://example.test/prices".to_string(),
            price_path: price_path.to_string(),
            date_path: None,
            date_format: None,
            currency_path: None,
            factor: None,
            invert: None,
            locale: None,
            headers: None,
            method: HttpMethod::Get,
            body: None,
            open_path: None,
            high_path: None,
            low_path: None,
            volume_path: None,
            default_price: None,
            date_timezone: None,
            public_only: false,
        }
    }

    fn source_with_url(provider_id: &str, kind: &str, url: &str) -> CustomProviderSource {
        let mut source = json_source("$.price");
        source.id = format!("{provider_id}:{kind}");
        source.provider_id = provider_id.to_string();
        source.kind = kind.to_string();
        source.url = url.to_string();
        source
    }

    struct MockCustomProviderRepository {
        providers: Vec<crate::custom_provider::CustomProviderWithSources>,
    }

    #[async_trait::async_trait]
    impl CustomProviderRepository for MockCustomProviderRepository {
        fn get_all(
            &self,
        ) -> crate::errors::Result<Vec<crate::custom_provider::CustomProviderWithSources>> {
            Ok(self.providers.clone())
        }

        fn get_source_by_kind(
            &self,
            provider_code: &str,
            kind: &str,
        ) -> crate::errors::Result<Option<CustomProviderSource>> {
            Ok(self
                .providers
                .iter()
                .find(|provider| provider.id == provider_code)
                .and_then(|provider| provider.sources.iter().find(|source| source.kind == kind))
                .cloned())
        }

        async fn create(
            &self,
            _payload: &crate::custom_provider::NewCustomProvider,
        ) -> crate::errors::Result<crate::custom_provider::CustomProviderWithSources> {
            unreachable!("not used by custom scraper provider tests")
        }

        async fn update(
            &self,
            _provider_code: &str,
            _payload: &crate::custom_provider::UpdateCustomProvider,
        ) -> crate::errors::Result<crate::custom_provider::CustomProviderWithSources> {
            unreachable!("not used by custom scraper provider tests")
        }

        async fn delete(&self, _provider_code: &str) -> crate::errors::Result<()> {
            unreachable!("not used by custom scraper provider tests")
        }

        fn get_asset_count_for_provider(&self, _provider_code: &str) -> crate::errors::Result<i64> {
            Ok(0)
        }
    }

    struct MockSecretStore;

    impl SecretStore for MockSecretStore {
        fn set_secret(&self, _service: &str, _secret: &str) -> crate::errors::Result<()> {
            Ok(())
        }

        fn get_secret(&self, _service: &str) -> crate::errors::Result<Option<String>> {
            Ok(None)
        }

        fn delete_secret(&self, _service: &str) -> crate::errors::Result<()> {
            Ok(())
        }
    }

    async fn fetch_html_fixture(
        date: &str,
        date_selector: Option<&str>,
        date_format: Option<&str>,
    ) -> MarketQuote {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let body = format!(
            r#"<div>as of <span class="nav-date">{date}</span></div>
               <span class="nav-price">$129.32</span>"#
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 512];
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let read = socket.read(&mut buffer).await.unwrap();
                assert!(read > 0, "expected complete request headers");
                request.extend_from_slice(&buffer[..read]);
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });

        let repo = Arc::new(MockCustomProviderRepository { providers: vec![] });
        let mut provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        provider.client = wealthfolio_http::client_builder()
            .timeout(Duration::from_secs(15))
            .no_proxy()
            .build()
            .expect("local fixture client");
        let mut source = source_with_url("test", "latest", &format!("http://{address}/quote"));
        source.format = "html".into();
        source.price_path = "span.nav-price".into();
        source.date_path = date_selector.map(str::to_owned);
        source.date_format = date_format.map(str::to_owned);
        source.date_timezone = Some("America/Toronto".into());

        let quote = provider
            .fetch_from_source(&source, "FUND", Some("USD"), None)
            .await
            .unwrap();
        server.await.unwrap();
        quote
    }

    #[tokio::test]
    async fn html_source_uses_configured_quote_date() {
        let quote =
            fetch_html_fixture("Nov 27, 2026", Some("span.nav-date"), Some("%b %d, %Y")).await;

        assert_eq!(
            quote.timestamp,
            Utc.with_ymd_and_hms(2026, 11, 27, 17, 0, 0).unwrap()
        );
        assert_eq!(quote.close, Decimal::new(12932, 2));
        assert_eq!(quote.currency, "USD");
        assert_eq!(quote.source, "CUSTOM_SCRAPER:test");
    }

    #[tokio::test]
    async fn html_source_recognizes_compact_quote_date_without_explicit_format() {
        let quote = fetch_html_fixture("20261127", Some("span.nav-date"), None).await;

        assert_eq!(
            quote.timestamp,
            Utc.with_ymd_and_hms(2026, 11, 27, 17, 0, 0).unwrap()
        );
    }

    #[tokio::test]
    async fn html_source_falls_back_to_fetch_time_without_a_parseable_date() {
        for (selector, format) in [
            (None, "%b %d, %Y"),
            (Some(".missing"), "%b %d, %Y"),
            (Some("["), "%b %d, %Y"),
            (Some("span.nav-date"), "%Y-%m-%d"),
        ] {
            let before = Utc::now();
            let quote = fetch_html_fixture("Nov 27, 2026", selector, Some(format)).await;
            assert!((before..=Utc::now()).contains(&quote.timestamp));
            assert_eq!(quote.close, Decimal::new(12932, 2));
        }
    }

    #[test]
    fn expand_url_uses_equity_identifier_isin_independently_from_symbol() {
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("LKPG"),
                mic: None,
            },
            identifiers: QuoteIdentifiers {
                isin: Some(Cow::Borrowed("SI0031101346")),
            },
            overrides: None,
            currency_hint: Some(Cow::Borrowed("EUR")),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: Some("local-exchange".to_string()),
        };

        let url = CustomScraperProvider::expand_url(
            "https://server/history/{ISIN}/{SYMBOL}/{FROM}/{TO}/json",
            "LKPG",
            Some(&context),
            Some("2026-03-13"),
            Some("2026-06-11"),
        );

        assert_eq!(
            url,
            "https://server/history/SI0031101346/LKPG/2026-03-13/2026-06-11/json"
        );
    }

    #[test]
    fn find_sources_includes_isin_only_general_sources() {
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![
                crate::custom_provider::CustomProviderWithSources {
                    id: "isin-source".to_string(),
                    name: "ISIN Source".to_string(),
                    description: String::new(),
                    enabled: true,
                    priority: 1,
                    use_as_fallback: true,
                    sources: vec![source_with_url(
                        "isin-source",
                        "latest",
                        "https://example.test/quotes/{ISIN}",
                    )],
                },
                crate::custom_provider::CustomProviderWithSources {
                    id: "static-source".to_string(),
                    name: "Static Source".to_string(),
                    description: String::new(),
                    enabled: true,
                    priority: 2,
                    use_as_fallback: true,
                    sources: vec![source_with_url(
                        "static-source",
                        "latest",
                        "https://example.test/quotes/static",
                    )],
                },
            ],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("LKPG"),
                mic: None,
            },
            identifiers: QuoteIdentifiers {
                isin: Some(Cow::Borrowed("SI0031101346")),
            },
            overrides: None,
            currency_hint: Some(Cow::Borrowed("EUR")),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let sources = provider.find_sources(&context, "latest").unwrap();

        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].provider_id, "isin-source");
        assert_eq!(sources[0].url, "https://example.test/quotes/{ISIN}");
    }

    #[test]
    fn find_sources_includes_body_only_identity_sources() {
        let mut body_source =
            source_with_url("body-source", "latest", "https://example.test/quotes");
        body_source.method = crate::custom_provider::HttpMethod::Post;
        body_source.body = Some(r#"{"isin":"{ISIN}"}"#.to_string());
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![crate::custom_provider::CustomProviderWithSources {
                id: "body-source".to_string(),
                name: "Body Source".to_string(),
                description: String::new(),
                enabled: true,
                priority: 1,
                use_as_fallback: true,
                sources: vec![body_source],
            }],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("LKPG"),
                mic: None,
            },
            identifiers: QuoteIdentifiers {
                isin: Some(Cow::Borrowed("SI0031101346")),
            },
            overrides: None,
            currency_hint: Some(Cow::Borrowed("EUR")),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let sources = provider.find_sources(&context, "latest").unwrap();

        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].provider_id, "body-source");
    }

    fn provider_with_scope(
        code: &str,
        use_as_fallback: bool,
        url: &str,
    ) -> crate::custom_provider::CustomProviderWithSources {
        crate::custom_provider::CustomProviderWithSources {
            id: code.to_string(),
            name: code.to_string(),
            description: String::new(),
            enabled: true,
            priority: 1,
            use_as_fallback,
            sources: vec![
                source_with_url(code, "latest", url),
                source_with_url(code, "historical", url),
            ],
        }
    }

    fn equity_context(custom_provider_code: Option<&str>) -> QuoteContext {
        QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: None,
            },
            identifiers: QuoteIdentifiers {
                isin: Some(Cow::Borrowed("US0378331005")),
            },
            overrides: None,
            currency_hint: Some(Cow::Borrowed("USD")),
            preferred_provider: custom_provider_code.map(|_| Cow::Borrowed("CUSTOM_SCRAPER")),
            bond_metadata: None,
            custom_provider_code: custom_provider_code.map(str::to_string),
        }
    }

    #[test]
    fn find_sources_skips_assigned_only_providers_for_unassigned_assets() {
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![
                provider_with_scope("private-fund", false, "https://fund.test/nav/{ISIN}"),
                provider_with_scope("general", true, "https://general.test/{SYMBOL}"),
            ],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));

        let sources = provider
            .find_sources(&equity_context(None), "latest")
            .unwrap();

        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].provider_id, "general");
    }

    #[test]
    fn find_sources_uses_assigned_only_provider_for_its_assigned_asset() {
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![provider_with_scope(
                "private-fund",
                false,
                "https://fund.test/nav/{ISIN}",
            )],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));

        let sources = provider
            .find_sources(&equity_context(Some("private-fund")), "historical")
            .unwrap();

        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].provider_id, "private-fund");
    }

    #[test]
    fn find_sources_explains_a_missing_assigned_provider() {
        let repo = Arc::new(MockCustomProviderRepository { providers: vec![] });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));

        let error = provider
            .find_sources(&equity_context(Some("deleted-fund")), "latest")
            .unwrap_err();

        assert!(error
            .to_string()
            .contains("'deleted-fund' is disabled, deleted, or has no 'latest' source"));
    }

    #[tokio::test]
    async fn custom_timeout_survives_quote_wrappers() {
        // Keep the socket open without replying, including the one retry.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/quote", listener.local_addr().unwrap());
        let mut config = provider_with_scope("fund", false, &url);
        config.sources.retain(|s| s.kind == "historical");
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![config],
        });
        let mut provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        provider.client = wealthfolio_http::client_builder()
            .no_proxy()
            .timeout(Duration::from_millis(50))
            .build()
            .unwrap();
        let result = provider
            .get_latest_quote(
                &equity_context(Some("fund")),
                ProviderInstrument::EquitySymbol {
                    symbol: Arc::from("FUND"),
                },
            )
            .await;
        assert!(
            matches!(result, Err(MarketDataError::Timeout { .. })),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn custom_429_survives_quote_wrappers_and_respects_default_price() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/quote", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    assert!(socket.read_buf(&mut request).await.unwrap() > 0);
                }
                socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            }
        });
        let context = equity_context(Some("fund"));
        let instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("FUND"),
        };
        let make_provider = |config| {
            let repo = Arc::new(MockCustomProviderRepository {
                providers: vec![config],
            });
            let mut provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
            provider.client = wealthfolio_http::client_builder()
                .no_proxy()
                .build()
                .unwrap();
            provider
        };
        for kind in ["latest", "historical"] {
            let mut config = provider_with_scope("fund", false, &url);
            config.sources.retain(|s| s.kind == kind);
            let provider = make_provider(config);
            let latest = provider
                .get_latest_quote(&context, instrument.clone())
                .await
                .unwrap_err();
            let history = provider
                .get_historical_quotes(&context, instrument.clone(), Utc::now(), Utc::now())
                .await
                .unwrap_err();
            for error in [latest, history] {
                assert!(
                    matches!(error, MarketDataError::RateLimited { .. }),
                    "{kind}: {error:?}"
                );
            }
        }

        // A failed latest request can still use the historical source and
        // its configured default price, even if both endpoints return 429.
        let mut config = provider_with_scope("fund", false, &url);
        config
            .sources
            .iter_mut()
            .find(|source| source.kind == "historical")
            .unwrap()
            .default_price = Some(42.0);
        let quote = make_provider(config)
            .get_latest_quote(&context, instrument)
            .await
            .unwrap();
        assert_eq!(quote.close, Decimal::from(42));
        server.abort();
    }

    #[tokio::test]
    async fn leftover_custom_code_under_another_provider_sends_no_request() {
        // The security now prefers Yahoo but its config still carries the old code.
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![provider_with_scope(
                "private-fund",
                false,
                "http://127.0.0.1:9/nav/{SYMBOL}",
            )],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        let mut context = equity_context(Some("private-fund"));
        context.preferred_provider = Some(Cow::Borrowed("YAHOO"));
        let instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("AAPL"),
        };

        let latest = provider
            .get_latest_quote(&context, instrument)
            .await
            .unwrap_err();

        assert!(matches!(latest, MarketDataError::NotSupported { .. }));
    }

    #[tokio::test]
    async fn assigned_only_provider_sends_no_request_for_unassigned_assets() {
        // Port 9 (discard) is never served here: any request would fail with a network
        // error instead of the NotSupported that proves no source was tried.
        let repo = Arc::new(MockCustomProviderRepository {
            providers: vec![provider_with_scope(
                "private-fund",
                false,
                "http://127.0.0.1:9/nav/{SYMBOL}",
            )],
        });
        let provider = CustomScraperProvider::new(repo, Arc::new(MockSecretStore));
        let context = equity_context(None);
        let instrument = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("AAPL"),
        };

        let latest = provider
            .get_latest_quote(&context, instrument.clone())
            .await
            .unwrap_err();
        let history = provider
            .get_historical_quotes(&context, instrument, Utc::now(), Utc::now())
            .await
            .unwrap_err();

        assert!(matches!(latest, MarketDataError::NotSupported { .. }));
        assert!(matches!(history, MarketDataError::NotSupported { .. }));
    }

    #[test]
    fn resolve_symbol_uses_legacy_bond_custom_provider_mapping() {
        let overrides = ProviderOverrides::from_json(&serde_json::json!({
            "CUSTOM:single-point": {
                "type": "bond_isin",
                "symbol": "SWB:US744330AA93"
            }
        }))
        .unwrap();
        let context = QuoteContext {
            instrument: InstrumentId::Bond {
                isin: Arc::from("US744330AA93"),
            },
            identifiers: Default::default(),
            overrides: Some(overrides),
            currency_hint: Some(Cow::Borrowed("USD")),
            preferred_provider: Some(Cow::Borrowed("CUSTOM_SCRAPER")),
            bond_metadata: None,
            custom_provider_code: Some("single-point".to_string()),
        };
        let source = CustomProviderSource {
            id: "source-1".to_string(),
            provider_id: "single-point".to_string(),
            kind: "latest".to_string(),
            format: "json".to_string(),
            url: "https://example.test/?ticker={SYMBOL}".to_string(),
            price_path: "$.price".to_string(),
            date_path: None,
            date_format: None,
            currency_path: None,
            factor: None,
            invert: None,
            locale: None,
            headers: None,
            method: HttpMethod::Get,
            body: None,
            open_path: None,
            high_path: None,
            low_path: None,
            volume_path: None,
            default_price: None,
            date_timezone: None,
            public_only: false,
        };

        assert_eq!(
            CustomScraperProvider::resolve_symbol(&context, &source, "US744330AA93"),
            "SWB:US744330AA93"
        );
    }

    #[test]
    fn extract_json_rows_expands_historical_date_placeholders() {
        let body = r#"{
            "series": {
                "2026-01-01": [{ "date": "2026-01-01", "close": "10.50", "open": "10.00" }],
                "2026-02-01": [{ "date": "2026-02-01", "close": "12.50", "open": "12.00" }]
            },
            "meta": {
                "currencyByTo": { "2026-02-01": "CAD" }
            }
        }"#;
        let mut source = json_source("$.series.{TO}[*].close");
        source.date_path = Some("$.series.{TO}[*].date".to_string());
        source.open_path = Some("$.series.{TO}[*].open".to_string());
        source.currency_path = Some("$.meta.currencyByTo.{TO}".to_string());
        let tctx = TemplateContext {
            symbol: "ABC",
            currency: "USD",
            isin: None,
            mic: None,
            from: Some("2026-01-01"),
            to: Some("2026-02-01"),
        };

        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].date, Some(ymd(2026, 2, 1)));
        assert_eq!(rows[0].close, 12.5);
        assert_eq!(rows[0].open, Some(12.0));

        let currency = resolve_currency(&source, body, &tctx).unwrap();
        assert_eq!(currency, "CAD");
    }

    #[test]
    fn extract_json_rows_supports_unicode_keys() {
        let body = r#"[
            { "净值日期": "2026-07-10T00:00:00.000", "单位净值": 1.4018 },
            { "净值日期": "2026-07-11T00:00:00.000", "单位净值": 1.4026 }
        ]"#;
        let mut source = json_source(r#"$[*]["单位净值"]"#);
        source.date_path = Some(r#"$[*]["净值日期"]"#.to_string());
        let tctx = TemplateContext {
            symbol: "001097",
            currency: "CNY",
            isin: None,
            mic: None,
            from: None,
            to: None,
        };

        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].date, Some(ymd(2026, 7, 10)));
        assert_eq!(rows[0].close, 1.4018);
        assert_eq!(rows[1].date, Some(ymd(2026, 7, 11)));
        assert_eq!(rows[1].close, 1.4026);
    }

    #[test]
    fn epoch_dates_use_the_source_date_timezone() {
        // Midnight on 2026-07-14 and 2026-07-15 in Asia/Shanghai, which is 16:00 UTC on
        // the day before.
        let body = r#"{"data":{"timestamp":[1783958400000,1784044800000],"close":[130.0,134.1]}}"#;
        let mut source = json_source("$.data.close[*]");
        source.date_path = Some("$.data.timestamp[*]".to_string());
        source.date_timezone = Some("Asia/Shanghai".to_string());
        let tctx = TemplateContext {
            symbol: "127114.SZ",
            currency: "CNY",
            isin: None,
            mic: None,
            from: None,
            to: None,
        };

        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();
        assert_eq!(rows[0].date, Some(ymd(2026, 7, 14)));
        assert_eq!(rows[1].date, Some(ymd(2026, 7, 15)));

        let quotes = rows_to_quotes(rows, &source, "CNY");
        assert_eq!(quotes[0].timestamp.date_naive(), ymd(2026, 7, 14));
        assert_eq!(quotes[1].timestamp.date_naive(), ymd(2026, 7, 15));

        // Without a date timezone the UTC date is kept.
        source.date_timezone = None;
        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();
        assert_eq!(rows[0].date, Some(ymd(2026, 7, 13)));
    }

    #[test]
    fn epoch_dates_at_utc_midnight_keep_their_date_in_timezones_behind_utc() {
        // One second before, exactly at, and one second after 2026-07-14T00:00:00Z.
        let body =
            r#"{"timestamp":[1783987199000,1783987200000,1783987201000],"close":[1.0,2.0,3.0]}"#;
        let mut source = json_source("$.close[*]");
        source.date_path = Some("$.timestamp[*]".to_string());
        source.date_timezone = Some("America/New_York".to_string());
        let tctx = TemplateContext {
            symbol: "FUND",
            currency: "USD",
            isin: None,
            mic: None,
            from: None,
            to: None,
        };

        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();
        let quotes = rows_to_quotes(rows, &source, "USD");
        let days: Vec<_> = quotes.iter().map(|q| q.timestamp.date_naive()).collect();
        assert_eq!(days, [ymd(2026, 7, 13), ymd(2026, 7, 14), ymd(2026, 7, 13)]);
    }

    #[test]
    fn json_mapping_paths_reuse_request_identity_context() {
        let body = r#"{
            "US0378331005": {
                "XNAS": { "price": 123.45, "currency": "USD" }
            }
        }"#;
        let mut source = json_source("$.{ISIN}.{MIC}.price");
        source.currency_path = Some("$.{ISIN}.{MIC}.currency".to_string());
        let tctx = TemplateContext {
            symbol: "AAPL",
            currency: "CAD",
            isin: Some("US0378331005"),
            mic: Some("XNAS"),
            from: None,
            to: None,
        };

        let rows = extract_json_rows(body, &source, &tctx, None).unwrap();
        let currency = resolve_currency(&source, body, &tctx).unwrap();

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].close, 123.45);
        assert_eq!(currency, "USD");
    }

    #[test]
    fn parse_date_iso_date_only() {
        assert_eq!(parse_date("2026-03-30", None), Some(ymd(2026, 3, 30)));
    }

    #[test]
    fn parse_date_iso_datetime_with_z() {
        assert_eq!(
            parse_date("2026-03-30T12:00:00Z", None),
            Some(ymd(2026, 3, 30))
        );
    }

    #[test]
    fn parse_date_iso_datetime_with_offset() {
        assert_eq!(
            parse_date("2026-04-03T07:39:00+00:00", None),
            Some(ymd(2026, 4, 3))
        );
    }

    #[test]
    fn parse_date_iso_datetime_preserves_local_date() {
        // 23:00 local on Apr 3 (UTC-05:00) is Apr 4 in UTC — we want the source's local date.
        assert_eq!(
            parse_date("2026-04-03T23:00:00-05:00", None),
            Some(ymd(2026, 4, 3))
        );
    }

    #[test]
    fn parse_date_iso_datetime_with_fractional_seconds() {
        assert_eq!(
            parse_date("2026-03-30T12:00:00.123Z", None),
            Some(ymd(2026, 3, 30))
        );
    }

    #[test]
    fn parse_date_iso_datetime_naive() {
        assert_eq!(
            parse_date("2026-03-30T12:00:00", None),
            Some(ymd(2026, 3, 30))
        );
    }

    #[test]
    fn parse_date_unix_seconds() {
        // 2024-04-01 00:00:00 UTC
        assert_eq!(parse_date("1711929600", None), Some(ymd(2024, 4, 1)));
    }

    #[test]
    fn parse_date_eight_digit_unix_seconds_when_not_a_valid_calendar_date() {
        assert_eq!(parse_date("20261301", None), Some(ymd(1970, 8, 23)));
    }

    #[test]
    fn parse_date_unix_millis() {
        assert_eq!(parse_date("1711929600000", None), Some(ymd(2024, 4, 1)));
    }

    #[test]
    fn parse_date_excel_serial() {
        // Excel day serial 45383 → 2024-04-01 (1899-12-30 + 45383 days)
        assert_eq!(parse_date("45383", None), Some(ymd(2024, 4, 1)));
    }

    #[test]
    fn parse_date_explicit_format() {
        assert_eq!(
            parse_date("2026-04-03T07:39:00+00:00", Some("%Y-%m-%dT%H:%M:%S%:z")),
            Some(ymd(2026, 4, 3))
        );
    }

    #[test]
    fn parse_date_empty_and_garbage() {
        assert_eq!(parse_date("", None), None);
        assert_eq!(parse_date("   ", None), None);
        assert_eq!(parse_date("not a date", None), None);
    }

    #[test]
    fn quote_page_history_rows_are_pinned() {
        // Same fixture as the custom provider detection tests: the history
        // table mixes closed and unclosed cells, a responsive date cell, a
        // dividend row and &nbsp; before the currency.
        let body = include_str!("../custom_provider/quote_page_fixture.html");
        let mut source = json_source("1:4");
        source.format = "html_table".to_string();
        source.date_path = Some("1:0".to_string());
        source.open_path = Some("1:1".to_string());
        source.high_path = Some("1:2".to_string());
        source.low_path = Some("1:3".to_string());
        source.volume_path = Some("1:5".to_string());

        let rows: Vec<_> = extract_table_rows(body, &source, Some("de-DE"))
            .into_iter()
            .map(|r| (r.date, r.open, r.high, r.low, r.close, r.volume))
            .collect();

        assert_eq!(
            rows,
            [
                (
                    Some(ymd(2026, 11, 4)),
                    Some(122.0),
                    Some(125.1),
                    Some(122.8),
                    123.45,
                    Some(1_234_567.0)
                ),
                (
                    Some(ymd(2026, 11, 3)),
                    Some(121.1),
                    Some(122.5),
                    Some(120.9),
                    122.2,
                    Some(987_654.0)
                ),
                (
                    Some(ymd(2026, 10, 31)),
                    Some(119.0),
                    Some(121.4),
                    Some(118.75),
                    121.0,
                    None
                ),
            ]
        );
    }
}
