//! Provider registry for orchestrating market data providers.
//!
//! The registry manages multiple providers, handling:
//! - Provider selection based on instrument kind, coverage, and capabilities
//! - Fallback to alternative providers on failure
//! - Rate limiting and circuit breaking
//! - Quote validation
//! - Diagnostic tracking for debugging provider selection

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use log::{debug, warn};

use super::{
    CircuitBreaker, FetchDiagnostics, QuoteValidator, RateLimitConfig, RateLimiter, SkipReason,
};
use crate::errors::{MarketDataError, RetryClass};
use crate::models::{
    AssetProfile, DividendEvent, InstrumentId, ProviderId, ProviderInstrument, Quote, QuoteContext,
    SearchResult, SplitEvent, UpcomingDividend,
};
use crate::provider::{MarketDataProvider, ProviderCapabilities, DATA_SOURCE_CUSTOM_SCRAPER};
use crate::resolver::{check_profile, ResolutionSource, SymbolResolver};

/// What a provider method returns.
type ProviderFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, MarketDataError>> + Send + 'a>>;

// Supplementary venue searches must not hold healthy general results for the HTTP timeout.
fn exchange_search_timeout() -> Duration {
    Duration::from_millis(
        wealthfolio_http::timeouts::policy()
            .provider
            .exchange_search_ms,
    )
}

// Search budgets are deliberately shorter than quote HTTP timeouts. Reuse the
// existing breaker under an operation key so search backoff cannot disable prices.
fn search_circuit_id(provider: &str) -> ProviderId {
    Cow::Owned(format!("{provider}:search"))
}

fn is_unverified_fallback(source: ResolutionSource) -> bool {
    source == ResolutionSource::RulesFallback
}

/// A security assigned to a custom provider is served by it alone, so its identifiers
/// never reach other providers when the custom source fails.
fn excluded_by_custom_assignment(
    provider: &dyn MarketDataProvider,
    context: &QuoteContext,
) -> bool {
    context.assigned_custom_provider().is_some() && provider.id() != DATA_SOURCE_CUSTOM_SCRAPER
}

/// Provider registry for orchestrating market data fetching.
pub struct ProviderRegistry {
    providers: Vec<Arc<dyn MarketDataProvider>>,
    resolver: Arc<dyn SymbolResolver>,
    rate_limiter: RateLimiter,
    circuit_breaker: CircuitBreaker,
    validator: QuoteValidator,
    /// User-configured priorities (provider_id -> priority).
    /// Lower values = higher priority. If not set, falls back to provider's default priority.
    custom_priorities: HashMap<String, i32>,
}

impl ProviderRegistry {
    /// Create a new provider registry.
    ///
    /// Automatically configures rate limits for each provider based on their
    /// declared `rate_limit()` capabilities.
    ///
    /// # Arguments
    ///
    /// * `providers` - List of market data providers
    /// * `resolver` - Symbol resolver for provider-specific symbol mapping
    pub fn new(
        providers: Vec<Arc<dyn MarketDataProvider>>,
        resolver: Arc<dyn SymbolResolver>,
    ) -> Self {
        Self::with_priorities(providers, resolver, HashMap::new())
    }

    /// Create a new provider registry with custom priorities.
    ///
    /// # Arguments
    ///
    /// * `providers` - List of market data providers
    /// * `resolver` - Symbol resolver for provider-specific symbol mapping
    /// * `custom_priorities` - User-configured priorities (provider_id -> priority).
    ///   Lower values = higher priority.
    pub fn with_priorities(
        providers: Vec<Arc<dyn MarketDataProvider>>,
        resolver: Arc<dyn SymbolResolver>,
        custom_priorities: HashMap<String, i32>,
    ) -> Self {
        let rate_limiter = RateLimiter::new();

        // Configure rate limits for each provider
        for provider in &providers {
            let limit = provider.rate_limit();
            let provider_id: ProviderId = Cow::Borrowed(provider.id());
            rate_limiter.configure(
                &provider_id,
                RateLimitConfig {
                    requests_per_minute: limit.requests_per_minute,
                    burst_capacity: limit.max_concurrency as f64,
                },
            );
        }

        Self {
            providers,
            resolver,
            rate_limiter,
            circuit_breaker: CircuitBreaker::new(),
            validator: QuoteValidator::new(),
            custom_priorities,
        }
    }

    /// Create a registry with custom configuration.
    pub fn with_config(
        providers: Vec<Arc<dyn MarketDataProvider>>,
        resolver: Arc<dyn SymbolResolver>,
        rate_limiter: RateLimiter,
        circuit_breaker: CircuitBreaker,
        validator: QuoteValidator,
    ) -> Self {
        Self {
            providers,
            resolver,
            rate_limiter,
            circuit_breaker,
            validator,
            custom_priorities: HashMap::new(),
        }
    }

    fn quote_provider_scope(provider: &ProviderId, context: &QuoteContext) -> ProviderId {
        match context.assigned_custom_provider() {
            Some(code) => Cow::Owned(format!("{provider}:quotes:custom:{code:?}")),
            None => Cow::Owned(format!("{provider}:quotes")),
        }
    }

    fn quote_scope(provider: &ProviderId, context: &QuoteContext, historical: bool) -> ProviderId {
        let provider_scope = Self::quote_provider_scope(provider, context);
        let assigned = context.assigned_custom_provider();
        let override_symbol = context.overrides.as_ref().and_then(|overrides| {
            assigned
                .and_then(|code| overrides.get(&format!("CUSTOM:{code}")))
                .or_else(|| overrides.get(provider))
        });
        // The scraper picks fallback feeds after admission. Include their candidate
        // symbols in stable order without loading feed settings on every check.
        let fallback_overrides =
            if provider.as_ref() == DATA_SOURCE_CUSTOM_SCRAPER && assigned.is_none() {
                context
                    .overrides
                    .iter()
                    .flat_map(|overrides| &overrides.overrides)
                    .filter(|(key, _)| key.starts_with("CUSTOM:"))
                    .collect::<BTreeMap<_, _>>()
            } else {
                BTreeMap::new()
            };
        Cow::Owned(format!(
            "{provider_scope}:{historical}:{:?}:{override_symbol:?}:{:?}:{fallback_overrides:?}",
            context.instrument, context.currency_hint
        ))
    }

    fn quote_allowed(
        &self,
        provider: &ProviderId,
        context: &QuoteContext,
        historical: bool,
    ) -> bool {
        let provider_scope = Self::quote_provider_scope(provider, context);
        self.circuit_breaker.is_allowed(provider)
            && self.circuit_breaker.is_allowed(&provider_scope)
            && self
                .circuit_breaker
                .is_allowed(&Self::quote_scope(provider, context, historical))
    }

    fn quote_permit(
        &self,
        provider: &ProviderId,
        context: &QuoteContext,
        historical: bool,
    ) -> Option<super::circuit_breaker::QuotePermit> {
        self.circuit_breaker.try_acquire(&[
            provider,
            &Self::quote_provider_scope(provider, context),
            &Self::quote_scope(provider, context, historical),
        ])
    }

    // Plain fetches have no diagnostics. Retain the cooldown only if there
    // isn't already a more specific provider error.
    fn skip_blocked_quote(
        &self,
        provider: &ProviderId,
        context: &QuoteContext,
        historical: bool,
        last_error: &mut Option<MarketDataError>,
    ) -> bool {
        if self.quote_allowed(provider, context, historical) {
            return false;
        }
        Self::note_cooldown(provider, last_error);
        true
    }

    fn note_cooldown(provider: &ProviderId, last_error: &mut Option<MarketDataError>) {
        if matches!(
            last_error,
            None | Some(
                MarketDataError::ResolutionFailed { .. } | MarketDataError::NotSupported { .. }
            )
        ) {
            *last_error = Some(MarketDataError::CircuitOpen {
                provider: provider.to_string(),
            });
        }
    }

    fn quote_success(&self, provider: &ProviderId, context: &QuoteContext, historical: bool) {
        self.circuit_breaker.record_success(provider);
        self.circuit_breaker
            .record_success(&Self::quote_provider_scope(provider, context));
        self.circuit_breaker
            .record_success(&Self::quote_scope(provider, context, historical));
    }

    fn quote_failure(
        &self,
        provider: &ProviderId,
        context: &QuoteContext,
        historical: bool,
        error: &MarketDataError,
    ) {
        let scope = match error {
            // Some providers report an empty successful response as a typed error.
            MarketDataError::NoDataForRange => {
                return self.quote_success(provider, context, historical)
            }
            MarketDataError::Timeout { .. } => Self::quote_scope(provider, context, historical),
            MarketDataError::RateLimited { .. } => Self::quote_provider_scope(provider, context),
            _ => return,
        };
        self.circuit_breaker.record_backoff(&scope);
    }

    // Backfill treats AllProvidersFailed as a completed attempt. If no provider
    // answered, report the first cooldown in provider preference order.
    fn quote_exhausted(diagnostics: &mut FetchDiagnostics) -> MarketDataError {
        let Some(blocked) = diagnostics
            .attempts
            .iter()
            .find(|attempt| matches!(attempt.skipped, Some(SkipReason::CircuitBreakerOpen)))
        else {
            return MarketDataError::AllProvidersFailed;
        };
        diagnostics.error_provider = Some(blocked.provider_id.clone());
        MarketDataError::CircuitOpen {
            provider: blocked.provider_id.to_string(),
        }
    }

    /// Validate every returned quote before replacement, without filtering bad rows.
    /// Uses ordinary history fetching; this cannot guarantee upstream completeness.
    /// An explicitly preferred provider is exclusive for replacement.
    pub async fn fetch_quotes_for_reset(
        &self,
        context: &QuoteContext,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Quote>, MarketDataError> {
        let mut last_error = None;
        for provider in self.ordered_providers(context, true) {
            if context
                .preferred_provider
                .as_ref()
                .is_some_and(|id| id.as_ref() != provider.id())
            {
                continue;
            }
            // Custom scrapers may turn a failed history request into a latest quote.
            if provider.id() == DATA_SOURCE_CUSTOM_SCRAPER {
                last_error.get_or_insert_with(|| MarketDataError::NotSupported {
                    operation: "history replacement (historical fetching may fall back to latest)"
                        .into(),
                    provider: provider.id().into(),
                });
                continue;
            }
            let provider_id: ProviderId = Cow::Borrowed(provider.id());
            if self.skip_blocked_quote(&provider_id, context, true, &mut last_error) {
                continue;
            }
            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(resolved) if !is_unverified_fallback(resolved.source) => resolved,
                Ok(_) => {
                    last_error.get_or_insert_with(|| MarketDataError::ResolutionFailed {
                        provider: provider_id.to_string(),
                    });
                    continue;
                }
                Err(error) => {
                    last_error.get_or_insert(error);
                    continue;
                }
            };
            self.rate_limiter.acquire(&provider_id).await;
            let Some(_permit) = self.quote_permit(&provider_id, context, true) else {
                Self::note_cooldown(&provider_id, &mut last_error);
                continue;
            };
            let result = async {
                let quotes = provider
                    .get_historical_quotes(context, resolved.instrument, start, end)
                    .await?;
                if quotes.is_empty() {
                    return Err(MarketDataError::NoDataForRange);
                }
                for quote in &quotes {
                    // Providers bucket daily prices at different intraday times.
                    // Validate UTC dates, rather than rejecting valid midnight/noon bars.
                    if quote.timestamp.date_naive() < start.date_naive()
                        || quote.timestamp.date_naive() > end.date_naive()
                    {
                        return Err(MarketDataError::ValidationFailed {
                            message:
                                "Reset history contains a quote outside the requested date range"
                                    .into(),
                        });
                    }
                    self.validator
                        .validate_for_instrument(quote, Some(&context.instrument))?;
                }
                Ok(quotes)
            }
            .await;
            match result {
                Ok(quotes) => {
                    self.quote_success(&provider_id, context, true);
                    return Ok(quotes);
                }
                Err(error) => {
                    self.quote_failure(&provider_id, context, true, &error);
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or(MarketDataError::NoProvidersAvailable))
    }

    /// Fetch quotes for an instrument.
    ///
    /// Tries providers in order:
    /// 1. Filter by asset kind capability
    /// 2. Sort by preferred_provider (if set) then priority
    /// 3. Check circuit breaker for each provider
    /// 4. Resolve symbol for provider
    /// 5. Apply rate limiting
    /// 6. Fetch quotes
    /// 7. Validate quotes
    /// 8. On failure, try next provider based on retry class
    pub async fn fetch_quotes(
        &self,
        context: &QuoteContext,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Quote>, MarketDataError> {
        let providers = self.ordered_providers(context, true); // true = historical

        if providers.is_empty() {
            warn!(
                "No providers available for asset kind: {:?}",
                context.instrument.kind()
            );
            return Err(MarketDataError::NoProvidersAvailable);
        }

        let mut last_error: Option<MarketDataError> = None;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            // Check circuit breaker
            if self.skip_blocked_quote(&provider_id, context, true, &mut last_error) {
                continue;
            }

            // Resolve symbol for this provider
            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(e) => {
                    debug!(
                        "Resolution failed for provider '{}': {:?}, trying next",
                        provider_id, e
                    );
                    continue;
                }
            };

            if is_unverified_fallback(resolved.source) {
                debug!(
                    "Skipping unverified bare-symbol fallback for provider '{}'",
                    provider_id
                );
                last_error.get_or_insert_with(|| MarketDataError::ResolutionFailed {
                    provider: provider_id.to_string(),
                });
                continue;
            }

            debug!(
                "Fetching quotes from provider '{}' with {:?} (source: {:?})",
                provider_id, resolved.instrument, resolved.source
            );

            // Rate limit
            self.rate_limiter.acquire(&provider_id).await;
            let Some(_permit) = self.quote_permit(&provider_id, context, true) else {
                Self::note_cooldown(&provider_id, &mut last_error);
                continue;
            };

            // Fetch quotes
            match provider
                .get_historical_quotes(context, resolved.instrument, start, end)
                .await
            {
                Ok(mut quotes) => {
                    self.quote_success(&provider_id, context, true);

                    // Validate quotes - store original count before drain
                    // Pass instrument context to skip volume validation for FX
                    let original_count = quotes.len();
                    let mut valid_quotes = Vec::with_capacity(original_count);
                    for quote in quotes.drain(..) {
                        match self
                            .validator
                            .validate_for_instrument(&quote, Some(&context.instrument))
                        {
                            Ok(()) => valid_quotes.push(quote),
                            Err(e) => {
                                debug!(
                                    "Quote validation failed for {:?}: {:?}",
                                    quote.timestamp, e
                                );
                            }
                        }
                    }

                    if valid_quotes.is_empty() && original_count > 0 {
                        warn!(
                            "All {} quotes from '{}' failed validation",
                            original_count, provider_id
                        );
                        last_error = Some(MarketDataError::ValidationFailed {
                            message: "All quotes failed validation".to_string(),
                        });
                        continue;
                    }

                    debug!(
                        "Successfully fetched {} valid quotes from '{}'",
                        valid_quotes.len(),
                        provider_id
                    );
                    return Ok(valid_quotes);
                }
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(e) => {
                    self.quote_failure(&provider_id, context, true, &e);
                    let retry_class = e.retry_class();

                    match retry_class {
                        RetryClass::Never => {
                            // Terminal error - don't try other providers
                            debug!(
                                "Terminal error from '{}': {:?}, not retrying",
                                provider_id, e
                            );
                            return Err(e);
                        }
                        RetryClass::FailoverWithPenalty
                        | RetryClass::CircuitOpen
                        | RetryClass::NextProvider => {
                            debug!(
                                "Provider '{}' failed with {:?}, trying next provider",
                                provider_id, e
                            );
                        }
                    }

                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or(MarketDataError::AllProvidersFailed))
    }

    /// Fetch the latest quote for an instrument.
    pub async fn fetch_latest_quote(
        &self,
        context: &QuoteContext,
    ) -> Result<Quote, MarketDataError> {
        let providers = self.ordered_providers(context, false); // false = latest

        if providers.is_empty() {
            return Err(MarketDataError::NoProvidersAvailable);
        }

        let mut last_error: Option<MarketDataError> = None;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            if self.skip_blocked_quote(&provider_id, context, false, &mut last_error) {
                continue;
            }

            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(_) => continue,
            };

            if is_unverified_fallback(resolved.source) {
                last_error.get_or_insert_with(|| MarketDataError::ResolutionFailed {
                    provider: provider_id.to_string(),
                });
                continue;
            }

            self.rate_limiter.acquire(&provider_id).await;
            let Some(_permit) = self.quote_permit(&provider_id, context, false) else {
                Self::note_cooldown(&provider_id, &mut last_error);
                continue;
            };

            match provider
                .get_latest_quote(context, resolved.instrument)
                .await
            {
                Ok(quote) => {
                    self.quote_success(&provider_id, context, false);

                    if let Err(e) = self
                        .validator
                        .validate_for_instrument(&quote, Some(&context.instrument))
                    {
                        warn!("Latest quote validation failed: {:?}", e);
                        last_error = Some(e);
                        continue;
                    }

                    return Ok(quote);
                }
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(e) => {
                    self.quote_failure(&provider_id, context, false, &e);
                    let retry_class = e.retry_class();

                    if retry_class == RetryClass::Never {
                        return Err(e);
                    }

                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or(MarketDataError::AllProvidersFailed))
    }

    /// Fetch split history for an instrument.
    ///
    /// Tries providers in order. Returns empty vec (not error) if no provider supports splits.
    pub async fn fetch_splits(
        &self,
        context: &QuoteContext,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Vec<SplitEvent> {
        let providers = self.ordered_providers(context, true);

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(_) => continue,
            };

            if is_unverified_fallback(resolved.source) {
                continue;
            }

            self.rate_limiter.acquire(&provider_id).await;

            match provider
                .get_splits(context, resolved.instrument, start, end)
                .await
            {
                Ok(splits) => return splits,
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(e) => {
                    warn!("Split fetch failed for provider '{}': {:?}", provider_id, e);
                    continue;
                }
            }
        }

        vec![]
    }

    /// Fetch cash dividend history for an instrument.
    ///
    /// Tries dividend-capable providers in order, using provider fallback semantics
    /// similar to quote fetching.
    pub async fn fetch_dividends(
        &self,
        context: &QuoteContext,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<DividendEvent>, MarketDataError> {
        let mut dividends = self
            .fetch_from_providers(
                context,
                |caps| caps.supports_dividends,
                |provider, instrument| provider.get_dividends(context, instrument, start, end),
            )
            .await?;
        dividends.sort_by_key(|d| d.date);
        Ok(dividends)
    }

    /// Fetch the dividends of an instrument that are announced but not paid yet,
    /// with the same fallback as `fetch_dividends`.
    pub async fn fetch_upcoming_dividends(
        &self,
        context: &QuoteContext,
    ) -> Result<Vec<UpcomingDividend>, MarketDataError> {
        let mut dividends = self
            .fetch_from_providers(
                context,
                |caps| caps.supports_upcoming_dividends,
                |provider, instrument| provider.get_upcoming_dividends(context, instrument),
            )
            .await?;
        dividends.sort_by_key(|d| d.ex_date);
        Ok(dividends)
    }

    /// The first answer to `fetch` among the providers that support it, in order.
    async fn fetch_from_providers<'a, T>(
        &'a self,
        context: &'a QuoteContext,
        supports: impl Fn(&ProviderCapabilities) -> bool,
        fetch: impl Fn(&'a dyn MarketDataProvider, ProviderInstrument) -> ProviderFuture<'a, T>,
    ) -> Result<T, MarketDataError> {
        let mut providers: Vec<_> = self
            .providers
            .iter()
            .filter(|p| {
                let caps = p.capabilities();
                supports(&caps)
                    && caps.supports_instrument(&context.instrument)
                    && !excluded_by_custom_assignment(p.as_ref(), context)
            })
            .collect();

        self.sort_by_preference(&mut providers, context);

        if providers.is_empty() {
            return Err(MarketDataError::NoProvidersAvailable);
        }

        let mut last_error: Option<MarketDataError> = None;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            if !self.circuit_breaker.is_allowed(&provider_id) {
                // What a provider that was asked answered says more.
                last_error.get_or_insert(MarketDataError::CircuitOpen {
                    provider: provider_id.to_string(),
                });
                continue;
            }

            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(e) => {
                    debug!(
                        "Dividend resolution failed for provider '{}': {:?}",
                        provider_id, e
                    );
                    continue;
                }
            };

            if is_unverified_fallback(resolved.source) {
                last_error = Some(MarketDataError::ResolutionFailed {
                    provider: provider_id.to_string(),
                });
                continue;
            }

            self.rate_limiter.acquire(&provider_id).await;

            match fetch(provider.as_ref(), resolved.instrument).await {
                Ok(dividends) => {
                    self.circuit_breaker.record_success(&provider_id);
                    return Ok(dividends);
                }
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(e) => {
                    let retry_class = e.retry_class();

                    if retry_class == RetryClass::Never {
                        return Err(e);
                    }

                    if matches!(
                        retry_class,
                        RetryClass::FailoverWithPenalty | RetryClass::CircuitOpen
                    ) {
                        self.circuit_breaker.record_failure(&provider_id);
                    }

                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or(MarketDataError::AllProvidersFailed))
    }

    /// Get providers ordered by preference for the given context.
    ///
    /// Orders providers by:
    /// 1. Filter to providers that support the instrument (kind + coverage)
    /// 2. Filter by operation capability (historical or latest)
    /// 3. Only the custom provider, if the security is assigned to one
    /// 4. Preferred provider first (if set and available)
    /// 5. Then by priority (lower is higher priority)
    ///
    /// # Arguments
    /// * `context` - The quote context with instrument info
    /// * `for_historical` - If true, filter by `supports_historical`; if false, by `supports_latest`
    fn ordered_providers(
        &self,
        context: &QuoteContext,
        for_historical: bool,
    ) -> Vec<&Arc<dyn MarketDataProvider>> {
        let mut providers: Vec<_> = self
            .providers
            .iter()
            .filter(|p| {
                if excluded_by_custom_assignment(p.as_ref(), context) {
                    return false;
                }
                let caps = p.capabilities();
                // Check instrument support
                if !caps.supports_instrument(&context.instrument) {
                    return false;
                }
                // Check operation capability
                if for_historical {
                    caps.supports_historical
                } else {
                    caps.supports_latest
                }
            })
            .collect();

        self.sort_by_preference(&mut providers, context);
        providers
    }

    /// The providers a history request for `context` tries, in order.
    pub fn historical_provider_ids(&self, context: &QuoteContext) -> Vec<&'static str> {
        self.ordered_providers(context, true)
            .into_iter()
            .map(|provider| provider.id())
            .collect()
    }

    /// Get profile-capable providers ordered by preference for the given context.
    fn ordered_profile_providers(
        &self,
        context: &QuoteContext,
    ) -> Vec<&Arc<dyn MarketDataProvider>> {
        let mut providers: Vec<_> = self
            .providers
            .iter()
            .filter(|p| {
                let caps = p.capabilities();
                caps.supports_profile
                    && caps.supports_instrument(&context.instrument)
                    && !excluded_by_custom_assignment(p.as_ref(), context)
            })
            .collect();

        self.sort_by_preference(&mut providers, context);
        providers
    }

    /// Filter providers for a fetch operation, recording skip reasons.
    fn filter_providers(
        &self,
        context: &QuoteContext,
        for_historical: bool,
        diagnostics: &mut FetchDiagnostics,
    ) -> Vec<&Arc<dyn MarketDataProvider>> {
        let mut eligible = Vec::new();

        for provider in &self.providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());
            if excluded_by_custom_assignment(provider.as_ref(), context) {
                diagnostics.record_skip(provider_id, SkipReason::AssignedToCustomProvider);
                continue;
            }
            let caps = provider.capabilities();

            // Check capability for fetch type
            if for_historical {
                if !caps.supports_historical {
                    diagnostics
                        .record_skip(provider_id.clone(), SkipReason::HistoricalNotSupported);
                    continue;
                }
            } else if !caps.supports_latest {
                diagnostics.record_skip(provider_id.clone(), SkipReason::LatestNotSupported);
                continue;
            }

            // Check instrument kind
            if !caps
                .instrument_kinds
                .contains(&context.instrument.instrument_kind())
            {
                diagnostics.record_skip(provider_id.clone(), SkipReason::InstrumentKindMismatch);
                continue;
            }

            // Check coverage
            if !caps.coverage.supports(&context.instrument) {
                let skip_reason = match &context.instrument {
                    InstrumentId::Equity { mic, .. } => {
                        if mic.is_none() && !caps.coverage.allow_unknown_mic {
                            SkipReason::UnknownMicRejected
                        } else {
                            SkipReason::MicNotCovered {
                                mic: mic.as_ref().map(|m| m.to_string()),
                            }
                        }
                    }
                    InstrumentId::Metal { quote, .. } => SkipReason::QuoteCurrencyMismatch {
                        expected: quote.to_string(),
                    },
                    _ => SkipReason::InstrumentKindMismatch,
                };
                diagnostics.record_skip(provider_id.clone(), skip_reason);
                continue;
            }

            eligible.push(provider);
        }

        self.sort_by_preference(&mut eligible, context);
        eligible
    }

    /// Sort providers by preference.
    ///
    /// Priority order:
    /// 1. Preferred provider (from context) always first
    /// 2. Custom user priorities (from settings) if configured
    /// 3. Provider's default priority as fallback
    fn sort_by_preference(
        &self,
        providers: &mut Vec<&Arc<dyn MarketDataProvider>>,
        context: &QuoteContext,
    ) {
        providers.sort_by_key(|p| {
            // Preferred provider always comes first
            if let Some(preferred) = &context.preferred_provider {
                if p.id() == preferred.as_ref() {
                    return i32::MIN;
                }
            }

            // Use custom priority if configured, otherwise use provider's default
            self.custom_priorities
                .get(p.id())
                .copied()
                .unwrap_or_else(|| p.priority() as i32)
        });
    }

    /// Get the list of registered providers.
    pub fn providers(&self) -> &[Arc<dyn MarketDataProvider>] {
        &self.providers
    }

    /// Check if a provider's circuit is open.
    pub fn is_circuit_open(&self, provider_id: &ProviderId) -> bool {
        !self.circuit_breaker.is_allowed(provider_id)
    }

    /// Reset a provider's circuit breaker.
    pub fn reset_circuit(&self, provider_id: &ProviderId) {
        self.circuit_breaker.reset_provider(provider_id);
    }

    /// Search for symbols matching the query.
    ///
    /// Tries providers that support search until one succeeds, and adds the
    /// results of providers that look the query up as one of their own
    /// identifiers. Those exact matches come first, so unscored text matches
    /// don't bury them.
    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let searched = self.search_providers(query).await;
        let mut looked_up = self.look_up_identifier(query).await;
        match searched {
            Ok(results) => {
                looked_up.extend(results);
                Ok(looked_up)
            }
            Err(_) if !looked_up.is_empty() => Ok(looked_up),
            Err(e) => Err(e),
        }
    }

    /// Results of providers that look `query` up as one of their own identifiers.
    ///
    /// These calls take no rate-limit token: such a provider meters its own
    /// requests, and a token per lookup would make an import that searches many
    /// rows skip lookups or wait for them.
    async fn look_up_identifier(&self, query: &str) -> Vec<SearchResult> {
        let mut results = Vec::new();
        for provider in self
            .providers
            .iter()
            .filter(|p| p.looks_up_identifier(query))
        {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            if !self.circuit_breaker.is_allowed(&provider_id) {
                warn!("Search: skipping '{}' — circuit breaker open", provider_id);
                continue;
            }

            match provider.search(query).await {
                Ok(found) => {
                    self.circuit_breaker.record_success(&provider_id);
                    results.extend(found);
                }
                Err(e) => {
                    warn!(
                        "Search: provider '{}' failed to look up '{}': {}",
                        provider_id, query, e
                    );
                    if matches!(
                        e.retry_class(),
                        RetryClass::FailoverWithPenalty | RetryClass::CircuitOpen
                    ) {
                        self.circuit_breaker.record_failure(&provider_id);
                    }
                }
            }
        }
        results
    }

    /// Try providers that support search until one succeeds.
    async fn search_providers(&self, query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
        let mut providers: Vec<_> = self
            .providers
            .iter()
            .filter(|p| p.capabilities().supports_search)
            .collect();
        providers.sort_by_key(|p| {
            self.custom_priorities
                .get(p.id())
                .copied()
                .unwrap_or_else(|| p.priority() as i32)
        });

        if providers.is_empty() {
            return Err(MarketDataError::NotSupported {
                operation: "search".to_string(),
                provider: "all".to_string(),
            });
        }

        let (scoped, general): (Vec<_>, Vec<_>) = providers
            .into_iter()
            .partition(|provider| provider.capabilities().coverage.is_exchange_scoped());
        let (searched, (extra, scoped_error)) = tokio::join!(
            self.search_in_priority_order(&general, query),
            self.search_exchange_scoped(&scoped, query)
        );
        match searched {
            Ok(mut results) => {
                for result in extra {
                    if !results.iter().any(|existing| {
                        existing.symbol.eq_ignore_ascii_case(&result.symbol)
                            && existing.exchange_mic == result.exchange_mic
                    }) {
                        results.push(result);
                    }
                }
                Ok(results)
            }
            Err(_) if !extra.is_empty() => Ok(extra),
            Err(MarketDataError::AllProvidersFailed) => {
                Err(scoped_error.unwrap_or(MarketDataError::AllProvidersFailed))
            }
            Err(error) => Err(error),
        }
    }

    async fn search_exchange_scoped(
        &self,
        providers: &[&Arc<dyn MarketDataProvider>],
        query: &str,
    ) -> (Vec<SearchResult>, Option<MarketDataError>) {
        let mut results = Vec::new();
        let mut last_error = None;
        for provider in providers {
            let id = Cow::Borrowed(provider.id());
            let search_id = search_circuit_id(provider.id());
            if !self.circuit_breaker.is_allowed(&id) || !self.circuit_breaker.is_allowed(&search_id)
            {
                continue;
            }
            // Imports search sequential rows: wait for a token rather than
            // dropping the venue candidate just because the burst is exhausted.
            let mut search_started = false;
            let request = async {
                self.rate_limiter.acquire(&id).await;
                search_started = true;
                provider.search(query).await
            };
            let response = tokio::time::timeout(exchange_search_timeout(), request).await;
            let result = match response {
                Ok(result) => result,
                Err(_) => {
                    // Local quota contention is not evidence of provider failure.
                    // Only an attempted search can penalize the search circuit.
                    if search_started {
                        self.circuit_breaker.record_failure(&search_id);
                    }
                    last_error = Some(MarketDataError::Timeout {
                        provider: id.to_string(),
                    });
                    continue;
                }
            };
            match result {
                Ok(found) => {
                    self.circuit_breaker.record_success(&search_id);
                    results.extend(found);
                }
                Err(error) => {
                    if matches!(
                        error.retry_class(),
                        RetryClass::FailoverWithPenalty | RetryClass::CircuitOpen
                    ) {
                        self.circuit_breaker.record_failure(&search_id);
                    }
                    last_error = Some(error);
                }
            }
        }
        (results, last_error)
    }

    async fn search_in_priority_order(
        &self,
        providers: &[&Arc<dyn MarketDataProvider>],
        query: &str,
    ) -> Result<Vec<SearchResult>, MarketDataError> {
        let mut last_error: Option<MarketDataError> = None;
        let mut fallback_results: Option<Vec<SearchResult>> = None;

        for (i, provider) in providers.iter().enumerate() {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            if !self.circuit_breaker.is_allowed(&provider_id) {
                warn!("Search: skipping '{}' — circuit breaker open", provider_id);
                continue;
            }

            // Primary provider: wait for rate limit token.
            // Fallback providers: skip if rate-limited (avoids multi-second stalls
            // when the primary returns empty for a speculative candidate).
            if i == 0 {
                self.rate_limiter.acquire(&provider_id).await;
            } else if !self.rate_limiter.try_acquire(&provider_id) {
                debug!(
                    "Search: skipping '{}' for '{}' — rate limited",
                    provider_id, query
                );
                continue;
            }

            match provider.search(query).await {
                Ok(results) if !results.is_empty() => {
                    self.circuit_breaker.record_success(&provider_id);
                    // If any result has MIC, return immediately
                    if results.iter().any(|r| r.exchange_mic.is_some())
                        || fallback_results.is_some()
                    {
                        return Ok(results);
                    }
                    // Save as fallback, try next provider for MIC-enriched results
                    fallback_results = Some(results);
                }
                Ok(_) => {
                    debug!(
                        "Provider '{}' returned no search results for '{}'",
                        provider_id, query
                    );
                }
                Err(MarketDataError::NotSupported { .. }) => {
                    continue;
                }
                Err(e) => {
                    warn!(
                        "Search: provider '{}' failed for '{}': {}",
                        provider_id, query, e
                    );
                    let retry_class = e.retry_class();
                    if matches!(
                        retry_class,
                        RetryClass::FailoverWithPenalty | RetryClass::CircuitOpen
                    ) {
                        self.circuit_breaker.record_failure(&provider_id);
                    }
                    last_error = Some(e);
                }
            }
        }

        if let Some(results) = fallback_results {
            return Ok(results);
        }

        Err(last_error.unwrap_or(MarketDataError::AllProvidersFailed))
    }

    /// Get asset profile for an instrument.
    ///
    /// Uses the same resolver as quote fetching to build provider-specific symbols
    /// (e.g., "VFV.TO" for Yahoo when the MIC is XTSE).
    ///
    /// Tries providers that support profiles until one succeeds.
    pub async fn get_profile(
        &self,
        context: &QuoteContext,
    ) -> Result<AssetProfile, MarketDataError> {
        let providers = self.ordered_profile_providers(context);

        if providers.is_empty() {
            return Err(MarketDataError::NotSupported {
                operation: "profile".to_string(),
                provider: "all".to_string(),
            });
        }

        let mut last_error: Option<MarketDataError> = None;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());

            if !self.circuit_breaker.is_allowed(&provider_id) {
                continue;
            }

            // Resolve the provider-specific symbol
            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(_) => continue, // Provider can't handle this instrument
            };

            if is_unverified_fallback(resolved.source) {
                continue;
            }

            let symbol = resolved.instrument.to_symbol_string();

            self.rate_limiter.acquire(&provider_id).await;

            match provider.get_profile(&symbol).await {
                Ok(profile) => {
                    // The provider answered, so it is healthy either way.
                    self.circuit_breaker.record_success(&provider_id);

                    // ...but a bare-ticker fallback may have answered for a
                    // different listing entirely. Discard rather than store it.
                    if let Err(mismatch) = check_profile(context, resolved.source, &profile) {
                        warn!(
                            "Discarding {} profile for '{}': it {}",
                            provider_id, symbol, mismatch
                        );
                        last_error = Some(MarketDataError::ValidationFailed {
                            message: format!(
                                "{} profile for '{}' {}",
                                provider_id, symbol, mismatch
                            ),
                        });
                        continue;
                    }

                    return Ok(profile);
                }
                Err(MarketDataError::NotSupported { .. }) => {
                    continue;
                }
                Err(MarketDataError::SymbolNotFound(_)) => {
                    // Terminal for this provider, try next
                    continue;
                }
                Err(e) => {
                    let retry_class = e.retry_class();
                    if matches!(
                        retry_class,
                        RetryClass::FailoverWithPenalty | RetryClass::CircuitOpen
                    ) {
                        self.circuit_breaker.record_failure(&provider_id);
                    }
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            MarketDataError::SymbolNotFound(format!("{:?}", context.instrument))
        }))
    }

    /// Fetch quotes for an instrument with diagnostics.
    ///
    /// Returns both the result and detailed diagnostics about which providers
    /// were tried, skipped, or failed. Useful for debugging provider selection.
    pub async fn fetch_quotes_with_diagnostics(
        &self,
        context: &QuoteContext,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> (Result<Vec<Quote>, MarketDataError>, FetchDiagnostics) {
        let mut diagnostics = FetchDiagnostics::new();
        let providers = self.filter_providers(context, true, &mut diagnostics);

        if providers.is_empty() {
            warn!(
                "No providers available for instrument: {:?}. Diagnostics: {}",
                context.instrument,
                diagnostics.summary()
            );
            return (Err(MarketDataError::NoProvidersAvailable), diagnostics);
        }

        // The most-preferred provider's failure explains the fetch best. Later
        // fallbacks failing must not replace it in the sync error.
        let mut first_error: Option<MarketDataError> = None;
        let mut saw_no_data = false;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());
            if !self.quote_allowed(&provider_id, context, true) {
                diagnostics.record_skip(provider_id, SkipReason::CircuitBreakerOpen);
                continue;
            }

            // Resolve symbol for this provider
            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(e) => {
                    diagnostics.record_skip(
                        provider_id.clone(),
                        SkipReason::ResolutionFailed {
                            message: format!("{:?}", e),
                        },
                    );
                    continue;
                }
            };

            if is_unverified_fallback(resolved.source) {
                diagnostics.record_skip(
                    provider_id.clone(),
                    SkipReason::ResolutionFailed {
                        message: "unverified bare-symbol fallback".to_string(),
                    },
                );
                continue;
            }

            debug!(
                "Fetching quotes from provider '{}' with {:?} (source: {:?})",
                provider_id, resolved.instrument, resolved.source
            );

            self.rate_limiter.acquire(&provider_id).await;
            let Some(_permit) = self.quote_permit(&provider_id, context, true) else {
                diagnostics.record_skip(provider_id, SkipReason::CircuitBreakerOpen);
                continue;
            };

            match provider
                .get_historical_quotes(context, resolved.instrument, start, end)
                .await
            {
                Ok(mut quotes) => {
                    self.quote_success(&provider_id, context, true);
                    let original_count = quotes.len();
                    if original_count == 0 {
                        diagnostics.record_error(
                            provider_id.clone(),
                            "No data returned for requested range".to_string(),
                        );
                        saw_no_data = true;
                        continue;
                    }

                    let mut valid_quotes = Vec::with_capacity(original_count);
                    for quote in quotes.drain(..) {
                        match self
                            .validator
                            .validate_for_instrument(&quote, Some(&context.instrument))
                        {
                            Ok(()) => valid_quotes.push(quote),
                            Err(e) => {
                                debug!(
                                    "Quote validation failed for {:?}: {:?}",
                                    quote.timestamp, e
                                );
                            }
                        }
                    }

                    if valid_quotes.is_empty() {
                        diagnostics.record_error(
                            provider_id.clone(),
                            "All quotes failed validation".to_string(),
                        );
                        if first_error.is_none() {
                            first_error = Some(MarketDataError::ValidationFailed {
                                message: "All quotes failed validation".to_string(),
                            });
                            diagnostics.error_provider = Some(provider_id.clone());
                        }
                        continue;
                    }

                    diagnostics.record_success(provider_id);
                    return (Ok(valid_quotes), diagnostics);
                }
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(MarketDataError::NoDataForRange) => {
                    self.quote_success(&provider_id, context, true);
                    diagnostics.record_error(
                        provider_id,
                        "No data returned for requested range".to_string(),
                    );
                    saw_no_data = true;
                    continue;
                }
                Err(e) => {
                    self.quote_failure(&provider_id, context, true, &e);
                    let retry_class = e.retry_class();
                    diagnostics.record_error(provider_id.clone(), format!("{:?}", e));

                    match retry_class {
                        // A terminal answer wins over an earlier failure: sync relies on its
                        // kind (e.g. "symbol not found" is non-fatal while backfilling).
                        RetryClass::Never => {
                            diagnostics.error_provider = Some(provider_id);
                            return (Err(e), diagnostics);
                        }
                        RetryClass::FailoverWithPenalty
                        | RetryClass::CircuitOpen
                        | RetryClass::NextProvider => {}
                    }

                    if first_error.is_none() {
                        first_error = Some(e);
                        diagnostics.error_provider = Some(provider_id);
                    }
                }
            }
        }

        warn!(
            "All providers failed. Diagnostics: {}",
            diagnostics.summary()
        );
        let error = first_error.unwrap_or_else(|| match Self::quote_exhausted(&mut diagnostics) {
            MarketDataError::AllProvidersFailed if saw_no_data => MarketDataError::NoDataForRange,
            error => error,
        });
        (Err(error), diagnostics)
    }

    /// Fetch latest quote for an instrument with diagnostics.
    pub async fn fetch_latest_quote_with_diagnostics(
        &self,
        context: &QuoteContext,
    ) -> (Result<Quote, MarketDataError>, FetchDiagnostics) {
        let mut diagnostics = FetchDiagnostics::new();
        let providers = self.filter_providers(context, false, &mut diagnostics);

        if providers.is_empty() {
            return (Err(MarketDataError::NoProvidersAvailable), diagnostics);
        }

        let mut last_error: Option<MarketDataError> = None;

        for provider in providers {
            let provider_id: ProviderId = Cow::Borrowed(provider.id());
            if !self.quote_allowed(&provider_id, context, false) {
                diagnostics.record_skip(provider_id, SkipReason::CircuitBreakerOpen);
                continue;
            }

            let resolved = match self.resolver.resolve(&provider_id, context) {
                Ok(r) => r,
                Err(e) => {
                    diagnostics.record_skip(
                        provider_id.clone(),
                        SkipReason::ResolutionFailed {
                            message: format!("{:?}", e),
                        },
                    );
                    continue;
                }
            };

            if is_unverified_fallback(resolved.source) {
                diagnostics.record_skip(
                    provider_id.clone(),
                    SkipReason::ResolutionFailed {
                        message: "unverified bare-symbol fallback".to_string(),
                    },
                );
                continue;
            }

            self.rate_limiter.acquire(&provider_id).await;
            let Some(_permit) = self.quote_permit(&provider_id, context, false) else {
                diagnostics.record_skip(provider_id, SkipReason::CircuitBreakerOpen);
                continue;
            };

            match provider
                .get_latest_quote(context, resolved.instrument)
                .await
            {
                Ok(quote) => {
                    self.quote_success(&provider_id, context, false);

                    if let Err(e) = self
                        .validator
                        .validate_for_instrument(&quote, Some(&context.instrument))
                    {
                        diagnostics.record_error(provider_id.clone(), format!("{:?}", e));
                        last_error = Some(e);
                        continue;
                    }

                    diagnostics.record_success(provider_id);
                    return (Ok(quote), diagnostics);
                }
                Err(MarketDataError::NotSupported { .. }) => continue,
                Err(e) => {
                    self.quote_failure(&provider_id, context, false, &e);
                    let retry_class = e.retry_class();
                    diagnostics.record_error(provider_id.clone(), format!("{:?}", e));

                    if retry_class == RetryClass::Never {
                        return (Err(e), diagnostics);
                    }

                    last_error = Some(e);
                }
            }
        }

        (
            Err(last_error.unwrap_or_else(|| Self::quote_exhausted(&mut diagnostics))),
            diagnostics,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Coverage, Currency, InstrumentKind, ProviderInstrument};
    use crate::provider::{ProviderCapabilities, RateLimit};
    use crate::resolver::{ResolutionSource, ResolvedInstrument, ResolverChain};
    use rust_decimal_macros::dec;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct MockProvider {
        id: &'static str,
        priority: u8,
        call_count: AtomicUsize,
        should_fail: bool,
        transient_ticker: Option<&'static str>,
        rate_limited: bool,
    }

    impl MockProvider {
        fn new(id: &'static str, priority: u8, should_fail: bool) -> Self {
            Self {
                id,
                priority,
                call_count: AtomicUsize::new(0),
                should_fail,
                transient_ticker: None,
                rate_limited: false,
            }
        }

        fn transient_error(&self, context: &QuoteContext) -> Option<MarketDataError> {
            if self.rate_limited {
                return Some(MarketDataError::RateLimited {
                    provider: self.id.to_string(),
                });
            }
            if matches!(&context.instrument, InstrumentId::Equity { ticker, .. } if Some(ticker.as_ref()) == self.transient_ticker)
            {
                return Some(MarketDataError::Timeout {
                    provider: self.id.to_string(),
                });
            }
            None
        }
    }

    #[async_trait::async_trait]
    impl MarketDataProvider for MockProvider {
        fn id(&self) -> &'static str {
            self.id
        }

        fn priority(&self) -> u8 {
            self.priority
        }

        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                instrument_kinds: &[InstrumentKind::Equity, InstrumentKind::Fx],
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
                requests_per_minute: 100,
                max_concurrency: 10,
                min_delay: Duration::ZERO,
            }
        }

        async fn get_latest_quote(
            &self,
            context: &QuoteContext,
            _instrument: ProviderInstrument,
        ) -> Result<Quote, MarketDataError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            if self.rate_limited {
                tokio::task::yield_now().await;
            }
            if let Some(error) = self.transient_error(context) {
                return Err(error);
            }

            if self.should_fail {
                Err(MarketDataError::ProviderError {
                    provider: self.id.to_string(),
                    message: "Mock failure".to_string(),
                })
            } else {
                Ok(Quote {
                    timestamp: Utc::now(),
                    open: Some(dec!(100)),
                    high: Some(dec!(105)),
                    low: Some(dec!(95)),
                    close: dec!(102),
                    volume: Some(dec!(1000)),
                    currency: "USD".to_string(),
                    source: self.id.to_string(),
                })
            }
        }

        async fn get_historical_quotes(
            &self,
            context: &QuoteContext,
            _instrument: ProviderInstrument,
            _start: DateTime<Utc>,
            _end: DateTime<Utc>,
        ) -> Result<Vec<Quote>, MarketDataError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            if let Some(error) = self.transient_error(context) {
                return Err(error);
            }

            if self.should_fail {
                Err(MarketDataError::ProviderError {
                    provider: self.id.to_string(),
                    message: "Mock failure".to_string(),
                })
            } else {
                Ok(vec![Quote {
                    timestamp: Utc::now(),
                    open: Some(dec!(100)),
                    high: Some(dec!(105)),
                    low: Some(dec!(95)),
                    close: dec!(102),
                    volume: Some(dec!(1000)),
                    currency: "USD".to_string(),
                    source: self.id.to_string(),
                }])
            }
        }
    }

    struct MockResolver;

    impl SymbolResolver for MockResolver {
        fn resolve(
            &self,
            _provider: &ProviderId,
            _context: &QuoteContext,
        ) -> Result<ResolvedInstrument, MarketDataError> {
            Ok(ResolvedInstrument {
                instrument: ProviderInstrument::EquitySymbol {
                    symbol: Arc::from("TEST"),
                },
                source: ResolutionSource::Rules,
            })
        }

        fn get_currency(
            &self,
            _provider: &ProviderId,
            _context: &QuoteContext,
        ) -> Option<Currency> {
            Some(Cow::Borrowed("USD"))
        }
    }

    struct FallbackResolver;

    impl SymbolResolver for FallbackResolver {
        fn resolve(
            &self,
            _provider: &ProviderId,
            _context: &QuoteContext,
        ) -> Result<ResolvedInstrument, MarketDataError> {
            Ok(ResolvedInstrument {
                instrument: ProviderInstrument::EquitySymbol {
                    symbol: Arc::from("COLLISION"),
                },
                source: ResolutionSource::RulesFallback,
            })
        }

        fn get_currency(
            &self,
            _provider: &ProviderId,
            _context: &QuoteContext,
        ) -> Option<Currency> {
            None
        }
    }

    #[derive(Default)]
    struct OperationCounts {
        latest: AtomicUsize,
        historical: AtomicUsize,
        splits: AtomicUsize,
        dividends: AtomicUsize,
        profile: AtomicUsize,
    }

    struct AllOperationsProvider {
        id: &'static str,
        counts: Arc<OperationCounts>,
    }

    #[async_trait::async_trait]
    impl MarketDataProvider for AllOperationsProvider {
        fn id(&self) -> &'static str {
            self.id
        }

        fn priority(&self) -> u8 {
            1
        }

        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                instrument_kinds: &[InstrumentKind::Equity],
                coverage: Coverage::global_best_effort(),
                supports_latest: true,
                supports_historical: true,
                supports_search: false,
                supports_profile: true,
                supports_dividends: true,
                supports_upcoming_dividends: true,
            }
        }

        fn rate_limit(&self) -> RateLimit {
            RateLimit::default()
        }

        async fn get_latest_quote(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
        ) -> Result<Quote, MarketDataError> {
            self.counts.latest.fetch_add(1, Ordering::SeqCst);
            unreachable!("unverified resolutions must not reach the provider")
        }

        async fn get_historical_quotes(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
            _start: DateTime<Utc>,
            _end: DateTime<Utc>,
        ) -> Result<Vec<Quote>, MarketDataError> {
            self.counts.historical.fetch_add(1, Ordering::SeqCst);
            unreachable!("unverified resolutions must not reach the provider")
        }

        async fn get_splits(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
            _start: DateTime<Utc>,
            _end: DateTime<Utc>,
        ) -> Result<Vec<SplitEvent>, MarketDataError> {
            self.counts.splits.fetch_add(1, Ordering::SeqCst);
            unreachable!("unverified resolutions must not reach the provider")
        }

        async fn get_dividends(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
            _start: DateTime<Utc>,
            _end: DateTime<Utc>,
        ) -> Result<Vec<DividendEvent>, MarketDataError> {
            self.counts.dividends.fetch_add(1, Ordering::SeqCst);
            unreachable!("unverified resolutions must not reach the provider")
        }

        async fn get_profile(&self, _symbol: &str) -> Result<AssetProfile, MarketDataError> {
            self.counts.profile.fetch_add(1, Ordering::SeqCst);
            unreachable!("unverified resolutions must not reach the provider")
        }
    }

    #[tokio::test]
    async fn unverified_fallback_never_reaches_market_data_operations() {
        let counts = Arc::new(OperationCounts::default());
        let provider: Arc<dyn MarketDataProvider> = Arc::new(AllOperationsProvider {
            id: "ALL_OPERATIONS",
            counts: Arc::clone(&counts),
        });
        let registry = ProviderRegistry::new(vec![provider], Arc::new(FallbackResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("COLLISION"),
                mic: Some(Cow::Borrowed("21XX")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        let now = Utc::now();

        assert!(registry.fetch_latest_quote(&context).await.is_err());
        assert!(registry.fetch_quotes(&context, now, now).await.is_err());
        assert!(registry
            .fetch_quotes_for_reset(&context, now, now)
            .await
            .is_err());
        assert!(registry.fetch_splits(&context, now, now).await.is_empty());
        assert!(registry.fetch_dividends(&context, now, now).await.is_err());
        assert!(registry.get_profile(&context).await.is_err());
        assert!(registry
            .fetch_latest_quote_with_diagnostics(&context)
            .await
            .0
            .is_err());
        assert!(registry
            .fetch_quotes_with_diagnostics(&context, now, now)
            .await
            .0
            .is_err());

        assert_eq!(counts.latest.load(Ordering::SeqCst), 0);
        assert_eq!(counts.historical.load(Ordering::SeqCst), 0);
        assert_eq!(counts.splits.load(Ordering::SeqCst), 0);
        assert_eq!(counts.dividends.load(Ordering::SeqCst), 0);
        assert_eq!(counts.profile.load(Ordering::SeqCst), 0);
    }

    fn equity_context(
        preferred_provider: Option<&'static str>,
        custom_provider_code: Option<&str>,
    ) -> QuoteContext {
        QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("FUNDA"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: preferred_provider.map(Cow::Borrowed),
            bond_metadata: None,
            custom_provider_code: custom_provider_code.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn timeout_backoff_is_independent_of_other_listings_and_operations() {
        let mut provider = MockProvider::new("PREFERRED", 1, false);
        provider.transient_ticker = Some("FUNDA");
        let provider = Arc::new(provider);
        let fallback = Arc::new(MockProvider::new("FALLBACK", 2, false));
        let registry =
            ProviderRegistry::new(vec![provider.clone(), fallback], Arc::new(MockResolver));
        let bad = equity_context(None, None);
        let mut good = bad.clone();
        good.instrument = InstrumentId::Equity {
            ticker: Arc::from("OTHER"),
            mic: Some(Cow::Borrowed("XNAS")),
        };
        let now = Utc::now();
        let start = now - chrono::Duration::days(1);
        let end = now + chrono::Duration::days(1);
        let (quotes, _) = registry
            .fetch_quotes_with_diagnostics(&bad, start, end)
            .await;
        assert_eq!(quotes.unwrap()[0].source, "FALLBACK");
        // Ordinary and reset history share the same cooldown; latest quotes do not.
        assert_eq!(
            registry.fetch_quotes(&bad, start, end).await.unwrap()[0].source,
            "FALLBACK"
        );
        assert_eq!(
            registry
                .fetch_quotes_for_reset(&bad, start, end)
                .await
                .unwrap()[0]
                .source,
            "FALLBACK"
        );
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 1);
        assert_eq!(
            registry.fetch_quotes(&good, start, end).await.unwrap()[0].source,
            "PREFERRED"
        );
        let (quote, _) = registry.fetch_latest_quote_with_diagnostics(&bad).await;
        assert_eq!(quote.unwrap().source, "FALLBACK");
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 3);
        assert!(!registry.is_circuit_open(&Cow::Borrowed("PREFERRED")));
    }

    #[tokio::test]
    async fn explicit_rate_limit_blocks_other_quote_listings_and_operations() {
        let mut provider = MockProvider::new("PREFERRED", 1, false);
        provider.rate_limited = true;
        let provider = Arc::new(provider);
        let fallback = Arc::new(MockProvider::new("FALLBACK", 2, false));
        let registry =
            ProviderRegistry::new(vec![provider.clone(), fallback], Arc::new(MockResolver));
        let first = equity_context(None, None);
        let mut second = first.clone();
        second.instrument = InstrumentId::Equity {
            ticker: Arc::from("OTHER"),
            mic: Some(Cow::Borrowed("XNAS")),
        };
        assert_eq!(
            registry.fetch_latest_quote(&first).await.unwrap().source,
            "FALLBACK"
        );
        let (quotes, _) = registry
            .fetch_quotes_with_diagnostics(
                &second,
                Utc::now() - chrono::Duration::days(1),
                Utc::now(),
            )
            .await;
        assert_eq!(quotes.unwrap()[0].source, "FALLBACK");
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 1);
        assert!(!registry.is_circuit_open(&Cow::Borrowed("PREFERRED")));
    }

    #[tokio::test]
    async fn quote_rate_limit_leaves_search_available_and_search_cannot_clear_it() {
        let provider = Arc::new(SearchProvider::new("YAHOO", 1, false, &["AAPL"]));
        let registry = ProviderRegistry::new(vec![provider.clone()], Arc::new(MockResolver));
        let id = Cow::Borrowed("YAHOO");
        let context = equity_context(None, None);
        registry.quote_failure(
            &id,
            &context,
            true,
            &MarketDataError::RateLimited {
                provider: id.to_string(),
            },
        );
        assert_eq!(
            symbols(&registry.search("AAPL").await.unwrap()),
            vec!["AAPL"]
        );
        assert!(!registry.quote_allowed(&id, &context, false));
    }

    #[tokio::test]
    async fn quote_recovery_allows_one_probe_across_operations() {
        let mut provider = MockProvider::new("TEST", 1, false);
        provider.rate_limited = true;
        let provider = Arc::new(provider);
        let mut registry = ProviderRegistry::new(vec![provider.clone()], Arc::new(MockResolver));
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                recovery_timeout: Duration::ZERO,
                ..Default::default()
            });
        let context = equity_context(None, None);
        registry
            .circuit_breaker
            .record_backoff(&Cow::Borrowed("TEST:quotes"));
        let now = Utc::now();
        let (probe, history, latest, reset) = tokio::join!(biased;
            registry.fetch_latest_quote(&context),
            registry.fetch_quotes_with_diagnostics(&context, now, now),
            registry.fetch_latest_quote_with_diagnostics(&context),
            registry.fetch_quotes_for_reset(&context, now, now),
        );
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 1);
        assert!(matches!(probe, Err(MarketDataError::RateLimited { .. })));
        for error in [
            history.0.unwrap_err(),
            latest.0.unwrap_err(),
            reset.unwrap_err(),
        ] {
            assert!(matches!(error, MarketDataError::CircuitOpen { .. }));
        }
    }

    #[tokio::test]
    async fn quote_cooldown_survives_empty_fallback() {
        let registry = ProviderRegistry::new(
            vec![
                Arc::new(MockProvider::new("TEST", 0, false)),
                Arc::new(EmptyHistoricalProvider {
                    call_count: Arc::new(AtomicUsize::new(0)),
                }),
            ],
            Arc::new(MockResolver),
        );
        registry
            .circuit_breaker
            .record_backoff(&Cow::Borrowed("TEST:quotes"));
        let now = Utc::now();
        let context = equity_context(None, None);
        let (result, diagnostics) = registry
            .fetch_quotes_with_diagnostics(&context, now, now)
            .await;
        assert!(matches!(result, Err(MarketDataError::CircuitOpen { .. })));
        assert_eq!(diagnostics.error_provider.as_deref(), Some("TEST"));
    }

    #[tokio::test]
    async fn quote_reset_empty_counts_once_toward_recovery() {
        let mut registry = ProviderRegistry::new(
            vec![Arc::new(EmptyHistoricalProvider {
                call_count: Arc::new(AtomicUsize::new(0)),
            })],
            Arc::new(MockResolver),
        );
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                failure_threshold: 1,
                recovery_timeout: Duration::ZERO,
                half_open_success_threshold: 2,
            });
        let id = Cow::Borrowed("EMPTY");
        registry.circuit_breaker.record_failure(&id);
        let now = Utc::now();
        let context = equity_context(None, None);
        assert!(matches!(
            registry.fetch_quotes_for_reset(&context, now, now).await,
            Err(MarketDataError::NoDataForRange)
        ));
        assert_eq!(
            registry.circuit_breaker.state(&id),
            crate::registry::circuit_breaker::CircuitState::HalfOpen
        );
    }

    #[test]
    fn quote_reset_clears_only_this_providers_quote_scopes() {
        let registry = ProviderRegistry::new(vec![], Arc::new(MockResolver));
        let id = Cow::Borrowed("TEST");
        let context = equity_context(None, None);
        let other = Cow::Borrowed("TEST2:quotes");
        let search = search_circuit_id(&id);
        for key in [
            &other,
            &search,
            &ProviderRegistry::quote_provider_scope(&id, &context),
            &ProviderRegistry::quote_scope(&id, &context, true),
        ] {
            registry.circuit_breaker.record_backoff(key);
        }
        registry.reset_circuit(&id);
        assert!(registry.quote_allowed(&id, &context, true));
        assert!(!registry.circuit_breaker.is_allowed(&other));
        assert!(!registry.circuit_breaker.is_allowed(&search));
    }

    #[test]
    fn quote_timeout_distinguishes_custom_symbol_overrides() {
        let registry = ProviderRegistry::new(vec![], Arc::new(MockResolver));
        let id = Cow::Borrowed(DATA_SOURCE_CUSTOM_SCRAPER);
        let context = |generic: &str, specific: Option<&str>| {
            let mut ctx = equity_context(Some(DATA_SOURCE_CUSTOM_SCRAPER), Some("feed"));
            let symbol = |value: &str| ProviderInstrument::EquitySymbol {
                symbol: Arc::from(value),
            };
            let mut overrides = crate::models::ProviderOverrides::new();
            overrides.insert(id.to_string(), symbol(generic));
            if let Some(value) = specific {
                overrides.insert("CUSTOM:feed".into(), symbol(value));
            }
            ctx.overrides = Some(overrides);
            ctx
        };
        let timeout = MarketDataError::Timeout {
            provider: id.to_string(),
        };

        registry.quote_failure(&id, &context("OLD", None), true, &timeout);
        assert!(!registry.quote_allowed(&id, &context("OLD", None), true));
        assert!(registry.quote_allowed(&id, &context("NEW", None), true));

        // A generic edit cannot bypass a timeout on the feed-specific symbol.
        registry.quote_failure(&id, &context("OLD", Some("FEED")), true, &timeout);
        assert!(!registry.quote_allowed(&id, &context("NEW", Some("FEED")), true));
        assert!(registry.quote_allowed(&id, &context("OLD", Some("OTHER")), true));
    }

    #[tokio::test]
    async fn fallback_quote_timeout_tracks_custom_feed_overrides() {
        let id = Cow::Borrowed(DATA_SOURCE_CUSTOM_SCRAPER);
        let provider = Arc::new(MockProvider::new(DATA_SOURCE_CUSTOM_SCRAPER, 1, false));
        let registry = ProviderRegistry::new(vec![provider.clone()], Arc::new(MockResolver));
        let context = |entries: &[(&str, &str)]| {
            let mut ctx = equity_context(None, None);
            let mut overrides = crate::models::ProviderOverrides::new();
            for &(key, value) in entries {
                overrides.insert(
                    key.into(),
                    ProviderInstrument::EquitySymbol {
                        symbol: Arc::from(value),
                    },
                );
            }
            ctx.overrides = Some(overrides);
            ctx
        };
        let old = context(&[("CUSTOM:a", "OLD"), ("CUSTOM:b", "B")]);
        let unchanged = context(&[("CUSTOM:b", "B"), ("YAHOO", "EDIT"), ("CUSTOM:a", "OLD")]);
        let new = context(&[("CUSTOM:a", "NEW"), ("CUSTOM:b", "B")]);
        let timeout = MarketDataError::Timeout {
            provider: id.to_string(),
        };
        registry.quote_failure(&id, &old, false, &timeout);
        assert!(matches!(
            registry.fetch_latest_quote(&unchanged).await,
            Err(MarketDataError::CircuitOpen { .. })
        ));
        registry
            .fetch_latest_quote_with_diagnostics(&new)
            .await
            .0
            .unwrap();
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 1);
        assert!(!registry.quote_allowed(&id, &old, false));

        // A fallback symbol edit must not bypass a built-in provider's timeout.
        let builtin = Cow::Borrowed("YAHOO");
        assert_eq!(
            ProviderRegistry::quote_scope(&builtin, &old, false),
            ProviderRegistry::quote_scope(&builtin, &new, false)
        );
    }

    #[tokio::test]
    async fn existing_quote_cooldown_survives_an_unverified_fallback() {
        let blocked = Arc::new(MockProvider::new("BLOCKED", 1, false));
        let fallback = Arc::new(MockProvider::new("FALLBACK", 2, false));
        let registry = ProviderRegistry::new(
            vec![blocked.clone(), fallback.clone()],
            Arc::new(FallbackResolver),
        );
        let context = equity_context(None, None);
        let id = Cow::Borrowed("BLOCKED");
        registry.quote_failure(
            &id,
            &context,
            true,
            &MarketDataError::RateLimited {
                provider: id.to_string(),
            },
        );
        let now = Utc::now();
        let (history, diagnostics) = registry
            .fetch_quotes_with_diagnostics(&context, now, now)
            .await;
        let (latest, latest_diagnostics) =
            registry.fetch_latest_quote_with_diagnostics(&context).await;
        for error in [
            registry.fetch_latest_quote(&context).await.unwrap_err(),
            registry.fetch_quotes(&context, now, now).await.unwrap_err(),
            registry
                .fetch_quotes_for_reset(&context, now, now)
                .await
                .unwrap_err(),
        ] {
            assert!(
                matches!(error, MarketDataError::CircuitOpen { .. }),
                "{error:?}"
            );
        }
        assert_eq!(blocked.call_count.load(Ordering::SeqCst), 0);
        assert_eq!(fallback.call_count.load(Ordering::SeqCst), 0);
        for (error, details) in [
            (history.unwrap_err(), diagnostics),
            (latest.unwrap_err(), latest_diagnostics),
        ] {
            assert!(
                matches!(&error, MarketDataError::CircuitOpen { provider } if provider == "BLOCKED"),
                "{error:?}"
            );
            assert_eq!(details.error_provider, Some(id.clone()));
        }
    }

    #[tokio::test]
    async fn existing_quote_cooldown_is_temporary_on_every_read_path() {
        let mut provider = MockProvider::new("PREFERRED", 1, false);
        provider.rate_limited = true;
        let provider = Arc::new(provider);
        let registry = ProviderRegistry::new(vec![provider.clone()], Arc::new(MockResolver));
        let context = equity_context(None, None);
        let now = Utc::now();
        assert!(matches!(
            registry.fetch_latest_quote(&context).await,
            Err(MarketDataError::RateLimited { .. })
        ));
        let errors = [
            registry
                .fetch_quotes_with_diagnostics(&context, now, now)
                .await
                .0
                .unwrap_err(),
            registry
                .fetch_latest_quote_with_diagnostics(&context)
                .await
                .0
                .unwrap_err(),
            registry.fetch_quotes(&context, now, now).await.unwrap_err(),
            registry
                .fetch_quotes_for_reset(&context, now, now)
                .await
                .unwrap_err(),
            registry.fetch_latest_quote(&context).await.unwrap_err(),
        ];
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 1);
        for error in errors {
            assert!(
                matches!(&error, MarketDataError::CircuitOpen { provider } if provider == "PREFERRED"),
                "{error:?}"
            );
        }
    }

    #[tokio::test]
    async fn quote_cooldown_during_token_wait_is_not_provider_exhaustion() {
        let provider = Arc::new(MockProvider::new("PREFERRED", 1, false));
        // The preferred provider waited for a token. A lower-priority
        // provider was already blocked before the wait.
        let blocked = Arc::new(MockProvider::new("BLOCKED", 2, false));
        let registry = ProviderRegistry::new(
            vec![blocked.clone(), provider.clone()],
            Arc::new(MockResolver),
        );
        let context = equity_context(None, None);
        registry
            .circuit_breaker
            .record_backoff(&ProviderRegistry::quote_provider_scope(
                &Cow::Borrowed("BLOCKED"),
                &context,
            ));
        let id = Cow::Borrowed("PREFERRED");
        let now = Utc::now();
        registry.rate_limiter.configure(
            &id,
            RateLimitConfig {
                requests_per_minute: 1200,
                burst_capacity: 1.0,
            },
        );
        registry.rate_limiter.acquire(&id).await;
        // Poll all fetches to the token wait before the competing failure.
        let throttle = async {
            registry.quote_failure(
                &id,
                &context,
                false,
                &MarketDataError::RateLimited {
                    provider: id.to_string(),
                },
            );
        };
        let (history, latest, plain_history, plain_latest, ()) = tokio::join!(biased;
            registry.fetch_quotes_with_diagnostics(&context, now, now),
            registry.fetch_latest_quote_with_diagnostics(&context),
            registry.fetch_quotes(&context, now, now),
            registry.fetch_latest_quote(&context),
            throttle
        );
        assert_eq!(blocked.call_count.load(Ordering::SeqCst), 0);
        assert!(matches!(
            plain_history,
            Err(MarketDataError::CircuitOpen { .. })
        ));
        assert!(matches!(
            plain_latest,
            Err(MarketDataError::CircuitOpen { .. })
        ));
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 0);
        for (error, diagnostics) in [
            (history.0.unwrap_err(), history.1),
            (latest.0.unwrap_err(), latest.1),
        ] {
            assert!(
                matches!(error, MarketDataError::CircuitOpen { .. }),
                "{error:?}"
            );
            assert_eq!(diagnostics.error_provider.as_ref(), Some(&id));
            assert!(matches!(
                diagnostics.attempts.last().unwrap().skipped,
                Some(SkipReason::CircuitBreakerOpen)
            ));
        }
    }

    #[tokio::test]
    async fn typed_no_data_restarts_quote_backoff_on_every_read_path() {
        // SearchProvider returns NoDataForRange for both quote operations.
        let provider = Arc::new(SearchProvider::new("YAHOO", 1, false, &[]));
        let mut registry = ProviderRegistry::new(vec![provider], Arc::new(MockResolver));
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                recovery_timeout: Duration::ZERO,
                ..Default::default()
            });
        let id = Cow::Borrowed("YAHOO");
        registry
            .rate_limiter
            .configure(&id, RateLimitConfig::default());
        let context = equity_context(None, None);
        let scope = ProviderRegistry::quote_provider_scope(&id, &context);
        let now = Utc::now();

        // Each new 429 also sets up the next recovery probe.
        let next_failure_count = |error| {
            assert!(matches!(error, MarketDataError::NoDataForRange));
            registry.circuit_breaker.record_backoff(&scope);
            registry.circuit_breaker.failure_count(&scope)
        };
        registry.circuit_breaker.record_backoff(&scope);
        let counts = [
            next_failure_count(
                registry
                    .fetch_quotes_with_diagnostics(&context, now, now)
                    .await
                    .0
                    .unwrap_err(),
            ),
            next_failure_count(registry.fetch_quotes(&context, now, now).await.unwrap_err()),
            next_failure_count(
                registry
                    .fetch_quotes_for_reset(&context, now, now)
                    .await
                    .unwrap_err(),
            ),
            next_failure_count(registry.fetch_latest_quote(&context).await.unwrap_err()),
            next_failure_count(
                registry
                    .fetch_latest_quote_with_diagnostics(&context)
                    .await
                    .0
                    .unwrap_err(),
            ),
        ];
        assert_eq!(counts, [1; 5]);
    }

    #[tokio::test]
    async fn quote_empty_history_clears_recovered_rate_limit() {
        let mut registry = ProviderRegistry::new(
            vec![Arc::new(EmptyHistoricalProvider {
                call_count: Arc::new(AtomicUsize::new(0)),
            })],
            Arc::new(MockResolver),
        );
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                recovery_timeout: Duration::ZERO,
                ..Default::default()
            });
        let id = Cow::Borrowed("EMPTY");
        let context = equity_context(None, None);
        let scope = ProviderRegistry::quote_provider_scope(&id, &context);
        registry.circuit_breaker.record_backoff(&scope);
        let now = Utc::now();
        let (result, _) = registry
            .fetch_quotes_with_diagnostics(&context, now, now)
            .await;
        assert!(matches!(result, Err(MarketDataError::NoDataForRange)));
        assert_eq!(registry.circuit_breaker.failure_count(&scope), 0);
        registry.circuit_breaker.record_backoff(&scope);
        let reset = registry.fetch_quotes_for_reset(&context, now, now).await;
        assert!(matches!(reset, Err(MarketDataError::NoDataForRange)));
        assert_eq!(registry.circuit_breaker.failure_count(&scope), 0);
    }

    #[test]
    fn quote_rate_limit_is_isolated_by_custom_assignment() {
        let registry = ProviderRegistry::new(vec![], Arc::new(MockResolver));
        let id = Cow::Borrowed(DATA_SOURCE_CUSTOM_SCRAPER);
        let first = equity_context(Some(DATA_SOURCE_CUSTOM_SCRAPER), Some("first"));
        let second = equity_context(Some(DATA_SOURCE_CUSTOM_SCRAPER), Some("second"));
        registry.quote_failure(
            &id,
            &first,
            true,
            &MarketDataError::RateLimited {
                provider: id.to_string(),
            },
        );
        assert!(!registry.quote_allowed(&id, &first, false));
        assert!(registry.quote_allowed(&id, &second, true));
    }

    #[tokio::test]
    async fn custom_assignment_keeps_every_operation_on_the_custom_provider() {
        let counts = Arc::new(OperationCounts::default());
        let builtin: Arc<dyn MarketDataProvider> = Arc::new(AllOperationsProvider {
            id: "YAHOO",
            counts: Arc::clone(&counts),
        });
        let custom = Arc::new(MockProvider::new(DATA_SOURCE_CUSTOM_SCRAPER, 50, true));
        let registry = ProviderRegistry::new(vec![builtin, custom.clone()], Arc::new(MockResolver));
        let context = equity_context(Some(DATA_SOURCE_CUSTOM_SCRAPER), Some("private-nav"));
        let now = Utc::now();

        assert!(registry.fetch_latest_quote(&context).await.is_err());
        assert!(registry.fetch_quotes(&context, now, now).await.is_err());
        assert!(registry
            .fetch_quotes_for_reset(&context, now, now)
            .await
            .is_err());
        assert!(registry.fetch_splits(&context, now, now).await.is_empty());
        assert!(registry.fetch_dividends(&context, now, now).await.is_err());
        assert!(registry.get_profile(&context).await.is_err());
        assert!(registry
            .fetch_latest_quote_with_diagnostics(&context)
            .await
            .0
            .is_err());
        let (history, diagnostics) = registry
            .fetch_quotes_with_diagnostics(&context, now, now)
            .await;

        assert!(history.is_err());
        assert!(diagnostics.skip_reasons().iter().any(|(id, reason)| {
            id.as_ref() == "YAHOO" && matches!(reason, SkipReason::AssignedToCustomProvider)
        }));
        assert!(custom.call_count.load(Ordering::SeqCst) > 0);
        assert_eq!(counts.latest.load(Ordering::SeqCst), 0);
        assert_eq!(counts.historical.load(Ordering::SeqCst), 0);
        assert_eq!(counts.splits.load(Ordering::SeqCst), 0);
        assert_eq!(counts.dividends.load(Ordering::SeqCst), 0);
        assert_eq!(counts.profile.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn stale_custom_code_does_not_restrict_another_preferred_provider() {
        let yahoo = Arc::new(MockProvider::new("YAHOO", 1, false));
        let registry = ProviderRegistry::new(vec![yahoo.clone()], Arc::new(MockResolver));
        let context = equity_context(Some("YAHOO"), Some("private-nav"));

        assert!(registry.fetch_latest_quote(&context).await.is_ok());
        assert_eq!(yahoo.call_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn diagnostics_report_the_most_preferred_providers_failure() {
        let preferred = Arc::new(MockProvider::new("PREFERRED", 1, true));
        let fallback = Arc::new(MockProvider::new("FALLBACK", 10, true));
        let registry = ProviderRegistry::new(
            vec![fallback.clone(), preferred.clone()],
            Arc::new(MockResolver),
        );
        let now = Utc::now();

        let (result, diagnostics) = registry
            .fetch_quotes_with_diagnostics(&equity_context(None, None), now, now)
            .await;

        match result {
            Err(MarketDataError::ProviderError { provider, .. }) => {
                assert_eq!(provider, "PREFERRED")
            }
            other => panic!("expected the preferred provider's error, got {other:?}"),
        }
        assert_eq!(diagnostics.error_provider.as_deref(), Some("PREFERRED"));
        assert_eq!(fallback.call_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn unknown_dotted_suffix_without_mic_never_reaches_a_provider() {
        let counts = Arc::new(OperationCounts::default());
        let provider: Arc<dyn MarketDataProvider> = Arc::new(AllOperationsProvider {
            id: "BOERSE_FRANKFURT",
            counts: Arc::clone(&counts),
        });
        let registry = ProviderRegistry::new(vec![provider], Arc::new(ResolverChain::new()));
        let now = Utc::now();

        for ticker in ["ABC.ZZ", "AAPL"] {
            let context = QuoteContext {
                instrument: InstrumentId::Equity {
                    ticker: Arc::from(ticker),
                    mic: None,
                },
                identifiers: Default::default(),
                overrides: None,
                currency_hint: None,
                preferred_provider: None,
                bond_metadata: None,
                custom_provider_code: None,
            };

            assert!(registry.fetch_latest_quote(&context).await.is_err());
            assert!(registry.fetch_quotes(&context, now, now).await.is_err());
            assert!(registry
                .fetch_quotes_for_reset(&context, now, now)
                .await
                .is_err());
            assert!(registry.fetch_splits(&context, now, now).await.is_empty());
            assert!(registry.fetch_dividends(&context, now, now).await.is_err());
            assert!(registry.get_profile(&context).await.is_err());
            assert!(registry
                .fetch_latest_quote_with_diagnostics(&context)
                .await
                .0
                .is_err());
            assert!(registry
                .fetch_quotes_with_diagnostics(&context, now, now)
                .await
                .0
                .is_err());
        }

        assert_eq!(counts.latest.load(Ordering::SeqCst), 0);
        assert_eq!(counts.historical.load(Ordering::SeqCst), 0);
        assert_eq!(counts.splits.load(Ordering::SeqCst), 0);
        assert_eq!(counts.dividends.load(Ordering::SeqCst), 0);
        assert_eq!(counts.profile.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn ambiguous_yahoo_suffix_without_mic_never_reaches_quote_provider() {
        let counts = Arc::new(OperationCounts::default());
        let provider: Arc<dyn MarketDataProvider> = Arc::new(AllOperationsProvider {
            id: "YAHOO",
            counts: Arc::clone(&counts),
        });
        let registry = ProviderRegistry::new(vec![provider], Arc::new(ResolverChain::new()));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("FOO.AE"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        assert!(registry.fetch_latest_quote(&context).await.is_err());
        assert_eq!(counts.latest.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn verified_us_bare_rules_reach_supported_quote_providers() {
        for provider_id in ["FINNHUB", "MARKETDATA_APP"] {
            let provider = Arc::new(MockProvider::new(provider_id, 1, false));
            let providers: Vec<Arc<dyn MarketDataProvider>> = vec![provider.clone()];
            let registry = ProviderRegistry::new(providers, Arc::new(ResolverChain::new()));
            let context = QuoteContext {
                instrument: InstrumentId::Equity {
                    ticker: Arc::from("AAPL"),
                    mic: Some(Cow::Borrowed("XNAS")),
                },
                identifiers: Default::default(),
                overrides: None,
                currency_hint: Some(Cow::Borrowed("USD")),
                preferred_provider: None,
                bond_metadata: None,
                custom_provider_code: None,
            };

            registry.fetch_latest_quote(&context).await.unwrap();
            assert_eq!(
                provider.call_count.load(Ordering::SeqCst),
                1,
                "{provider_id}"
            );
        }
    }

    #[tokio::test]
    async fn enabled_amfi_only_prices_funds_that_chose_it() {
        let amfi = Arc::new(MockProvider::new("AMFI", 1, false));
        let yahoo = Arc::new(MockProvider::new("YAHOO", 5, false));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![amfi.clone(), yahoo.clone()];
        let registry = ProviderRegistry::new(providers, Arc::new(ResolverChain::new()));
        let mut fund = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("0P0000YWL1"),
                mic: Some(Cow::Borrowed("XBOM")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: Some(Cow::Borrowed("INR")),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        fund.identifiers.isin = Some(Cow::Borrowed("INF879O01027"));
        let now = Utc::now();

        // AMFI ranks first, but an INR fund with an INF ISIN didn't choose it.
        registry.fetch_quotes(&fund, now, now).await.unwrap();
        registry.fetch_latest_quote(&fund).await.unwrap();
        assert_eq!(amfi.call_count.load(Ordering::SeqCst), 0);
        assert_eq!(yahoo.call_count.load(Ordering::SeqCst), 2);

        fund.preferred_provider = Some(Cow::Borrowed("AMFI"));
        registry.fetch_quotes(&fund, now, now).await.unwrap();
        registry.fetch_latest_quote(&fund).await.unwrap();
        assert_eq!(amfi.call_count.load(Ordering::SeqCst), 2);
        assert_eq!(yahoo.call_count.load(Ordering::SeqCst), 2);
    }

    struct EmptyHistoricalProvider {
        call_count: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl MarketDataProvider for EmptyHistoricalProvider {
        fn id(&self) -> &'static str {
            "EMPTY"
        }

        fn priority(&self) -> u8 {
            1
        }

        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                instrument_kinds: &[InstrumentKind::Equity],
                coverage: Coverage::global_best_effort(),
                supports_latest: false,
                supports_historical: true,
                supports_search: false,
                supports_profile: false,
                supports_dividends: false,
                supports_upcoming_dividends: false,
            }
        }

        fn rate_limit(&self) -> RateLimit {
            RateLimit::default()
        }

        async fn get_latest_quote(
            &self,
            _: &QuoteContext,
            _: ProviderInstrument,
        ) -> Result<Quote, MarketDataError> {
            unreachable!()
        }

        async fn get_historical_quotes(
            &self,
            _: &QuoteContext,
            _: ProviderInstrument,
            _: DateTime<Utc>,
            _: DateTime<Utc>,
        ) -> Result<Vec<Quote>, MarketDataError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn test_empty_historical_result_falls_back_to_next_provider() {
        let empty_calls = Arc::new(AtomicUsize::new(0));
        let fallback = Arc::new(MockProvider::new("FALLBACK", 10, false));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(EmptyHistoricalProvider {
                call_count: empty_calls.clone(),
            }),
            fallback.clone(),
        ];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let (result, _) = registry
            .fetch_quotes_with_diagnostics(&context, Utc::now(), Utc::now())
            .await;
        let quotes = result.unwrap();

        assert_eq!(empty_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fallback.call_count.load(Ordering::SeqCst), 1);
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].source, "FALLBACK");
    }

    #[tokio::test]
    async fn test_empty_historical_result_returns_no_data_without_fallback() {
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![Arc::new(EmptyHistoricalProvider {
            call_count: Arc::new(AtomicUsize::new(0)),
        })];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let (result, _) = registry
            .fetch_quotes_with_diagnostics(&context, Utc::now(), Utc::now())
            .await;

        assert!(matches!(result, Err(MarketDataError::NoDataForRange)));
    }

    #[tokio::test]
    async fn test_empty_result_does_not_mask_provider_error() {
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("FAILING", 0, true)),
            Arc::new(EmptyHistoricalProvider {
                call_count: Arc::new(AtomicUsize::new(0)),
            }),
        ];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let (result, _) = registry
            .fetch_quotes_with_diagnostics(&context, Utc::now(), Utc::now())
            .await;

        assert!(matches!(
            result,
            Err(MarketDataError::ProviderError { provider, .. }) if provider == "FAILING"
        ));
    }

    #[test]
    fn test_provider_ordering_by_priority() {
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("LOW_PRIORITY", 20, false)),
            Arc::new(MockProvider::new("HIGH_PRIORITY", 5, false)),
            Arc::new(MockProvider::new("MED_PRIORITY", 10, false)),
        ];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);

        // Use a known MIC so coverage check passes
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let ordered = registry.ordered_providers(&context, true);

        assert_eq!(ordered[0].id(), "HIGH_PRIORITY");
        assert_eq!(ordered[1].id(), "MED_PRIORITY");
        assert_eq!(ordered[2].id(), "LOW_PRIORITY");
    }

    #[test]
    fn test_preferred_provider_first() {
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("PROVIDER_A", 5, false)),
            Arc::new(MockProvider::new("PROVIDER_B", 10, false)),
            Arc::new(MockProvider::new("PROVIDER_C", 15, false)),
        ];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);

        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: Some(Cow::Borrowed("PROVIDER_C")),
            bond_metadata: None,
            custom_provider_code: None,
        };

        let ordered = registry.ordered_providers(&context, true);

        // PROVIDER_C should be first despite having lowest priority
        assert_eq!(ordered[0].id(), "PROVIDER_C");
        assert_eq!(ordered[1].id(), "PROVIDER_A");
        assert_eq!(ordered[2].id(), "PROVIDER_B");
    }

    #[test]
    fn test_filter_by_instrument_kind() {
        struct CryptoOnlyProvider;

        #[async_trait::async_trait]
        impl MarketDataProvider for CryptoOnlyProvider {
            fn id(&self) -> &'static str {
                "CRYPTO_ONLY"
            }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    instrument_kinds: &[InstrumentKind::Crypto],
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
                    requests_per_minute: 100,
                    max_concurrency: 10,
                    min_delay: Duration::ZERO,
                }
            }
            async fn get_latest_quote(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Quote, MarketDataError> {
                unimplemented!()
            }
            async fn get_historical_quotes(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<Quote>, MarketDataError> {
                unimplemented!()
            }
        }

        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("EQUITY_PROVIDER", 5, false)),
            Arc::new(CryptoOnlyProvider),
        ];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);

        // Equity context should only include EQUITY_PROVIDER
        let equity_context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let equity_providers = registry.ordered_providers(&equity_context, true);
        assert_eq!(equity_providers.len(), 1);
        assert_eq!(equity_providers[0].id(), "EQUITY_PROVIDER");

        // Crypto context should only include CRYPTO_ONLY
        let crypto_context = QuoteContext {
            instrument: InstrumentId::Crypto {
                base: Arc::from("BTC"),
                quote: Cow::Borrowed("USD"),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let crypto_providers = registry.ordered_providers(&crypto_context, true);
        assert_eq!(crypto_providers.len(), 1);
        assert_eq!(crypto_providers[0].id(), "CRYPTO_ONLY");
    }

    #[test]
    fn test_filter_by_coverage() {
        struct UsOnlyProvider;

        #[async_trait::async_trait]
        impl MarketDataProvider for UsOnlyProvider {
            fn id(&self) -> &'static str {
                "US_ONLY"
            }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    instrument_kinds: &[InstrumentKind::Equity],
                    coverage: Coverage::us_only_strict(),
                    supports_latest: true,
                    supports_historical: true,
                    supports_search: false,
                    supports_profile: false,
                    supports_dividends: false,
                    supports_upcoming_dividends: false,
                }
            }
            fn rate_limit(&self) -> RateLimit {
                RateLimit::default()
            }
            async fn get_latest_quote(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Quote, MarketDataError> {
                unimplemented!()
            }
            async fn get_historical_quotes(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<Quote>, MarketDataError> {
                unimplemented!()
            }
        }

        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![Arc::new(UsOnlyProvider)];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);

        // US equity should be supported
        let us_context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        assert_eq!(registry.ordered_providers(&us_context, true).len(), 1);

        // Canadian equity should be filtered out
        let ca_context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("SHOP"),
                mic: Some(Cow::Borrowed("XTSE")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        assert_eq!(registry.ordered_providers(&ca_context, true).len(), 0);

        // Unknown MIC should be filtered out (strict mode)
        let unknown_context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        assert_eq!(registry.ordered_providers(&unknown_context, true).len(), 0);
    }

    #[test]
    fn test_custom_priorities_override_defaults() {
        // Providers with hardcoded priorities: 5, 10, 20
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("PROVIDER_A", 5, false)), // Default priority 5
            Arc::new(MockProvider::new("PROVIDER_B", 10, false)), // Default priority 10
            Arc::new(MockProvider::new("PROVIDER_C", 20, false)), // Default priority 20
        ];

        // Custom priorities: C=1 (highest), A=50 (lowest), B not set (uses default 10)
        let mut custom_priorities = HashMap::new();
        custom_priorities.insert("PROVIDER_C".to_string(), 1); // Override to highest priority
        custom_priorities.insert("PROVIDER_A".to_string(), 50); // Override to lowest priority

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::with_priorities(providers, resolver, custom_priorities);

        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let ordered = registry.ordered_providers(&context, true);

        // Order should be: C (priority 1), B (priority 10 default), A (priority 50)
        assert_eq!(ordered[0].id(), "PROVIDER_C");
        assert_eq!(ordered[1].id(), "PROVIDER_B");
        assert_eq!(ordered[2].id(), "PROVIDER_A");
    }

    #[test]
    fn test_preferred_provider_overrides_custom_priorities() {
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(MockProvider::new("PROVIDER_A", 5, false)),
            Arc::new(MockProvider::new("PROVIDER_B", 10, false)),
            Arc::new(MockProvider::new("PROVIDER_C", 20, false)),
        ];

        // Custom priorities: A=1 (highest)
        let mut custom_priorities = HashMap::new();
        custom_priorities.insert("PROVIDER_A".to_string(), 1);
        custom_priorities.insert("PROVIDER_B".to_string(), 2);
        custom_priorities.insert("PROVIDER_C".to_string(), 3);

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::with_priorities(providers, resolver, custom_priorities);

        // Request with preferred_provider = PROVIDER_C (lowest custom priority)
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: Some(Cow::Borrowed("PROVIDER_C")),
            bond_metadata: None,
            custom_provider_code: None,
        };

        let ordered = registry.ordered_providers(&context, true);

        // Preferred provider should still come first
        assert_eq!(ordered[0].id(), "PROVIDER_C");
        assert_eq!(ordered[1].id(), "PROVIDER_A");
        assert_eq!(ordered[2].id(), "PROVIDER_B");
    }

    #[tokio::test]
    async fn test_get_profile_respects_coverage_and_preference() {
        struct ProfileProvider {
            id: &'static str,
            coverage: Coverage,
            call_count: Arc<AtomicUsize>,
        }

        #[async_trait::async_trait]
        impl MarketDataProvider for ProfileProvider {
            fn id(&self) -> &'static str {
                self.id
            }

            fn priority(&self) -> u8 {
                10
            }

            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    instrument_kinds: &[InstrumentKind::Equity],
                    coverage: self.coverage,
                    supports_latest: false,
                    supports_historical: false,
                    supports_search: false,
                    supports_profile: true,
                    supports_dividends: false,
                    supports_upcoming_dividends: false,
                }
            }

            fn rate_limit(&self) -> RateLimit {
                RateLimit::default()
            }

            async fn get_latest_quote(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Quote, MarketDataError> {
                unreachable!()
            }

            async fn get_historical_quotes(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<Quote>, MarketDataError> {
                unreachable!()
            }

            async fn get_profile(&self, _: &str) -> Result<AssetProfile, MarketDataError> {
                self.call_count.fetch_add(1, Ordering::SeqCst);
                Ok(AssetProfile::with_name(self.id))
            }
        }

        let us_calls = Arc::new(AtomicUsize::new(0));
        let global_calls = Arc::new(AtomicUsize::new(0));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(ProfileProvider {
                id: "US_ONLY_PROFILE",
                coverage: Coverage::us_only_strict(),
                call_count: us_calls.clone(),
            }),
            Arc::new(ProfileProvider {
                id: "GLOBAL_PROFILE",
                coverage: Coverage::global_best_effort(),
                call_count: global_calls.clone(),
            }),
        ];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);

        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("SHOP"),
                mic: Some(Cow::Borrowed("XTSE")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: Some(Cow::Borrowed("US_ONLY_PROFILE")),
            bond_metadata: None,
            custom_provider_code: None,
        };

        let profile = registry.get_profile(&context).await.unwrap();
        assert_eq!(profile.name.as_deref(), Some("GLOBAL_PROFILE"));
        assert_eq!(us_calls.load(Ordering::SeqCst), 0);
        assert_eq!(global_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn test_fetch_dividends_falls_back_and_sorts() {
        struct DividendProvider {
            id: &'static str,
            priority: u8,
            call_count: Arc<AtomicUsize>,
            should_fail: bool,
        }

        #[async_trait::async_trait]
        impl MarketDataProvider for DividendProvider {
            fn id(&self) -> &'static str {
                self.id
            }

            fn priority(&self) -> u8 {
                self.priority
            }

            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    instrument_kinds: &[InstrumentKind::Equity],
                    coverage: Coverage::global_best_effort(),
                    supports_latest: false,
                    supports_historical: false,
                    supports_search: false,
                    supports_profile: false,
                    supports_dividends: true,
                    supports_upcoming_dividends: true,
                }
            }

            fn rate_limit(&self) -> RateLimit {
                RateLimit::default()
            }

            async fn get_latest_quote(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Quote, MarketDataError> {
                unreachable!()
            }

            async fn get_historical_quotes(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<Quote>, MarketDataError> {
                unreachable!()
            }

            async fn get_dividends(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<DividendEvent>, MarketDataError> {
                self.call_count.fetch_add(1, Ordering::SeqCst);

                if self.should_fail {
                    return Err(MarketDataError::ProviderError {
                        provider: self.id.to_string(),
                        message: "Mock failure".to_string(),
                    });
                }

                Ok(vec![
                    DividendEvent {
                        amount: 0.3,
                        date: 2,
                        currency: None,
                    },
                    DividendEvent {
                        amount: 0.2,
                        date: 1,
                        currency: None,
                    },
                ])
            }

            async fn get_upcoming_dividends(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Vec<UpcomingDividend>, MarketDataError> {
                if self.should_fail {
                    return Err(MarketDataError::NotSupported {
                        operation: "upcoming_dividends".to_string(),
                        provider: self.id.to_string(),
                    });
                }
                Ok(vec![UpcomingDividend {
                    ex_date: chrono::NaiveDate::MAX,
                    payment_date: None,
                    amount: None,
                    currency: None,
                }])
            }
        }

        let first_calls = Arc::new(AtomicUsize::new(0));
        let fallback_calls = Arc::new(AtomicUsize::new(0));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![
            Arc::new(DividendProvider {
                id: "FIRST",
                priority: 5,
                call_count: first_calls.clone(),
                should_fail: true,
            }),
            Arc::new(DividendProvider {
                id: "FALLBACK",
                priority: 10,
                call_count: fallback_calls.clone(),
                should_fail: false,
            }),
        ];

        let resolver = Arc::new(MockResolver);
        let registry = ProviderRegistry::new(providers, resolver);
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: Some(Cow::Borrowed("XNAS")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let dividends = registry
            .fetch_dividends(&context, Utc::now(), Utc::now())
            .await
            .unwrap();

        assert_eq!(first_calls.load(Ordering::SeqCst), 1);
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            dividends.iter().map(|d| d.date).collect::<Vec<_>>(),
            vec![1, 2]
        );

        // A provider without upcoming dividends leaves them to the next one.
        let upcoming = registry.fetch_upcoming_dividends(&context).await.unwrap();
        assert_eq!(upcoming.len(), 1);

        // The answer of a provider that was asked is the error, not that
        // another was skipped.
        while registry
            .circuit_breaker
            .is_allowed(&Cow::Borrowed("FALLBACK"))
        {
            registry
                .circuit_breaker
                .record_failure(&Cow::Borrowed("FALLBACK"));
        }
        let error = registry
            .fetch_dividends(&context, Utc::now(), Utc::now())
            .await
            .unwrap_err();
        assert!(matches!(error, MarketDataError::ProviderError { .. }));
    }

    /// An unknown venue must not be sent to a profile provider because a bare
    /// ticker can identify a different listing.
    #[tokio::test]
    async fn test_get_profile_skips_an_unconfirmed_fallback() {
        struct WrongListingProvider {
            calls: Arc<AtomicUsize>,
        }

        #[async_trait::async_trait]
        impl MarketDataProvider for WrongListingProvider {
            fn id(&self) -> &'static str {
                "WRONG_LISTING"
            }

            fn priority(&self) -> u8 {
                10
            }

            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities {
                    instrument_kinds: &[InstrumentKind::Equity],
                    coverage: Coverage::global_best_effort(),
                    supports_latest: false,
                    supports_historical: false,
                    supports_search: false,
                    supports_profile: true,
                    supports_dividends: false,
                    supports_upcoming_dividends: false,
                }
            }

            fn rate_limit(&self) -> RateLimit {
                RateLimit::default()
            }

            async fn get_latest_quote(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
            ) -> Result<Quote, MarketDataError> {
                unreachable!()
            }

            async fn get_historical_quotes(
                &self,
                _: &QuoteContext,
                _: ProviderInstrument,
                _: DateTime<Utc>,
                _: DateTime<Utc>,
            ) -> Result<Vec<Quote>, MarketDataError> {
                unreachable!()
            }

            async fn get_profile(&self, _: &str) -> Result<AssetProfile, MarketDataError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                unreachable!("unverified resolutions must not reach the provider")
            }
        }

        struct FallbackResolver;

        impl SymbolResolver for FallbackResolver {
            fn resolve(
                &self,
                _provider: &ProviderId,
                _context: &QuoteContext,
            ) -> Result<ResolvedInstrument, MarketDataError> {
                Ok(ResolvedInstrument {
                    instrument: ProviderInstrument::EquitySymbol {
                        symbol: Arc::from("FEQT"),
                    },
                    source: ResolutionSource::RulesFallback,
                })
            }

            fn get_currency(
                &self,
                _provider: &ProviderId,
                _context: &QuoteContext,
            ) -> Option<Currency> {
                None
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![Arc::new(WrongListingProvider {
            calls: Arc::clone(&calls),
        })];
        let registry = ProviderRegistry::new(providers, Arc::new(FallbackResolver));

        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("FEQT"),
                mic: Some(Cow::Borrowed("NEOE")),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: Some(Cow::Borrowed("CAD")),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };

        let error = registry.get_profile(&context).await.unwrap_err();

        assert!(matches!(error, MarketDataError::SymbolNotFound(_)));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    struct ResetProvider {
        base: MockProvider,
        prices: Vec<rust_decimal::Decimal>,
        timestamp: Option<DateTime<Utc>>,
    }

    #[async_trait::async_trait]
    impl MarketDataProvider for ResetProvider {
        fn id(&self) -> &'static str {
            self.base.id()
        }
        fn priority(&self) -> u8 {
            self.base.priority()
        }
        fn capabilities(&self) -> ProviderCapabilities {
            self.base.capabilities()
        }
        fn rate_limit(&self) -> RateLimit {
            self.base.rate_limit()
        }
        async fn get_latest_quote(
            &self,
            context: &QuoteContext,
            instrument: ProviderInstrument,
        ) -> Result<Quote, MarketDataError> {
            self.base.get_latest_quote(context, instrument).await
        }
        async fn get_historical_quotes(
            &self,
            _: &QuoteContext,
            _: ProviderInstrument,
            start: DateTime<Utc>,
            _: DateTime<Utc>,
        ) -> Result<Vec<Quote>, MarketDataError> {
            self.base.call_count.fetch_add(1, Ordering::SeqCst);
            if self.base.should_fail {
                return Err(MarketDataError::ValidationFailed {
                    message: "History fetch failed".into(),
                });
            }
            Ok(self
                .prices
                .iter()
                .map(|price| {
                    Quote::new(
                        self.timestamp.unwrap_or(start),
                        *price,
                        "USD".into(),
                        self.id().into(),
                    )
                })
                .collect())
        }
    }

    fn reset_provider(
        id: &'static str,
        prices: Vec<rust_decimal::Decimal>,
        fail: bool,
    ) -> Arc<ResetProvider> {
        Arc::new(ResetProvider {
            base: MockProvider::new(id, 1, fail),
            prices,
            timestamp: None,
        })
    }

    #[tokio::test]
    async fn reset_rejects_any_invalid_row_and_empty_history() {
        for prices in [vec![], vec![dec!(100), dec!(-1)]] {
            let provider = reset_provider("TEST", prices, false);
            let registry = ProviderRegistry::new(vec![provider], Arc::new(MockResolver));
            let context = QuoteContext {
                instrument: InstrumentId::Equity {
                    ticker: Arc::from("TEST"),
                    mic: None,
                },
                identifiers: Default::default(),
                overrides: None,
                currency_hint: None,
                preferred_provider: None,
                bond_metadata: None,
                custom_provider_code: None,
            };
            assert!(registry
                .fetch_quotes_for_reset(&context, Utc::now(), Utc::now())
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn reset_preferred_failure_does_not_fallback() {
        let preferred = reset_provider("PREFERRED", vec![], true);
        let fallback = reset_provider("FALLBACK", vec![dec!(100)], false);
        let registry = ProviderRegistry::new(
            vec![preferred.clone(), fallback.clone()],
            Arc::new(MockResolver),
        );
        let mut context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        context.preferred_provider = Some(Cow::Borrowed("PREFERRED"));
        assert!(registry
            .fetch_quotes_for_reset(&context, Utc::now(), Utc::now())
            .await
            .is_err());
        assert_eq!(preferred.base.call_count.load(Ordering::SeqCst), 1);
        assert_eq!(fallback.base.call_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn reset_without_preference_tries_next_eligible_response() {
        let invalid = reset_provider("INVALID", vec![dec!(-1)], false);
        let fallback = reset_provider("FALLBACK", vec![dec!(100)], false);
        let registry = ProviderRegistry::new(vec![invalid, fallback], Arc::new(MockResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        let quotes = registry
            .fetch_quotes_for_reset(&context, Utc::now(), Utc::now())
            .await
            .unwrap();
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].source, "FALLBACK");
    }

    #[tokio::test]
    async fn reset_rejects_custom_scraper_latest_fallback() {
        let provider = Arc::new(MockProvider::new(DATA_SOURCE_CUSTOM_SCRAPER, 1, false));
        let registry = ProviderRegistry::new(vec![provider.clone()], Arc::new(MockResolver));
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        assert!(registry
            .fetch_quotes_for_reset(&context, Utc::now(), Utc::now())
            .await
            .is_err());
        assert_eq!(provider.call_count.load(Ordering::SeqCst), 0);
    }
    #[tokio::test]
    async fn reset_validates_requested_dates_without_requiring_exact_times() {
        let start = DateTime::parse_from_rfc3339("2025-01-02T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2025-01-03T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("TEST"),
                mic: None,
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: None,
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        for (timestamp, accepted) in [
            ("1970-01-01T00:00:00Z", false),
            ("2025-01-01T23:59:59Z", false),
            ("2025-01-04T00:00:00Z", false),
            ("2025-01-02T00:00:00Z", true),
            ("2025-01-03T23:59:59Z", true),
        ] {
            let provider = Arc::new(ResetProvider {
                base: MockProvider::new("TEST", 1, false),
                prices: vec![dec!(100)],
                timestamp: Some(
                    DateTime::parse_from_rfc3339(timestamp)
                        .unwrap()
                        .with_timezone(&Utc),
                ),
            });
            let registry = ProviderRegistry::new(vec![provider], Arc::new(MockResolver));
            assert_eq!(
                registry
                    .fetch_quotes_for_reset(&context, start, end)
                    .await
                    .is_ok(),
                accepted,
                "timestamp {timestamp}"
            );
        }
    }

    /// A free-text search provider, or one that looks up only ISIN-shaped
    /// queries (starting with "INF") as its own identifiers.
    struct SearchProvider {
        id: &'static str,
        priority: u8,
        identifier_lookup: bool,
        coverage: Coverage,
        delay: Duration,
        results: Vec<SearchResult>,
        fails: bool,
        times_out: bool,
        searches: AtomicUsize,
    }

    impl SearchProvider {
        fn new(id: &'static str, priority: u8, identifier_lookup: bool, symbols: &[&str]) -> Self {
            Self {
                id,
                priority,
                identifier_lookup,
                coverage: Coverage::global_best_effort(),
                delay: Duration::ZERO,
                results: symbols
                    .iter()
                    .map(|symbol| {
                        let result = SearchResult::new(*symbol, *symbol, "", "MUTUALFUND")
                            .with_data_source(id);
                        // Free-text results come from an exchange, as Yahoo's do.
                        if identifier_lookup {
                            result
                        } else {
                            result.with_exchange_mic("XBOM")
                        }
                    })
                    .collect(),
                fails: false,
                times_out: false,
                searches: AtomicUsize::new(0),
            }
        }

        fn failing(mut self) -> Self {
            self.fails = true;
            self
        }

        fn searches(&self) -> usize {
            self.searches.load(Ordering::SeqCst)
        }
    }

    #[async_trait::async_trait]
    impl MarketDataProvider for SearchProvider {
        fn id(&self) -> &'static str {
            self.id
        }

        fn priority(&self) -> u8 {
            self.priority
        }

        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                instrument_kinds: &[InstrumentKind::Equity],
                coverage: self.coverage,
                supports_latest: true,
                supports_historical: true,
                supports_search: !self.identifier_lookup,
                supports_profile: false,
                supports_dividends: false,
                supports_upcoming_dividends: false,
            }
        }

        fn rate_limit(&self) -> RateLimit {
            // One request a minute: a call that took a token would wait.
            RateLimit {
                requests_per_minute: 1,
                max_concurrency: 1,
                min_delay: Duration::ZERO,
            }
        }

        fn looks_up_identifier(&self, query: &str) -> bool {
            self.identifier_lookup && query.starts_with("INF")
        }

        async fn search(&self, _query: &str) -> Result<Vec<SearchResult>, MarketDataError> {
            self.searches.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(self.delay).await;
            if self.times_out {
                return Err(MarketDataError::Timeout {
                    provider: self.id.to_string(),
                });
            }
            if self.fails {
                return Err(MarketDataError::ProviderError {
                    provider: self.id.to_string(),
                    message: "Mock failure".to_string(),
                });
            }
            Ok(self.results.clone())
        }

        async fn get_latest_quote(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
        ) -> Result<Quote, MarketDataError> {
            Err(MarketDataError::NoDataForRange)
        }

        async fn get_historical_quotes(
            &self,
            _context: &QuoteContext,
            _instrument: ProviderInstrument,
            _start: DateTime<Utc>,
            _end: DateTime<Utc>,
        ) -> Result<Vec<Quote>, MarketDataError> {
            Err(MarketDataError::NoDataForRange)
        }
    }

    fn symbols(results: &[SearchResult]) -> Vec<&str> {
        results
            .iter()
            .map(|result| result.symbol.as_str())
            .collect()
    }

    #[tokio::test]
    async fn search_puts_identifier_lookups_before_listed_results() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["0P0000YWL1.BO"]));
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &["122639"]));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![yahoo.clone(), amfi.clone()];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));

        let results = registry.search("INF879O01027").await.unwrap();

        // Yahoo's result has an exchange, which used to end the search.
        assert_eq!(symbols(&results), vec!["122639", "0P0000YWL1.BO"]);
        assert_eq!(results[0].data_source.as_deref(), Some("AMFI"));
        assert_eq!((yahoo.searches(), amfi.searches()), (1, 1));
    }

    #[tokio::test]
    async fn search_does_not_call_lookups_for_other_queries() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["0P0000YWL1.BO"]));
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &["122639"]));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![yahoo.clone(), amfi.clone()];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));

        let results = registry.search("Parag Parikh").await.unwrap();

        assert_eq!(symbols(&results), vec!["0P0000YWL1.BO"]);
        // Not a search provider either, so free text never reaches it.
        assert_eq!(amfi.searches(), 0);
    }

    #[tokio::test]
    async fn search_returns_lookups_when_search_providers_find_nothing() {
        let empty = Arc::new(SearchProvider::new("YAHOO", 1, false, &[]));
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &["142916", "143451"]));
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![empty, amfi];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
        assert_eq!(
            symbols(&registry.search("INF204KB1XN0").await.unwrap()),
            vec!["142916", "143451"]
        );

        // Without any search provider, a lookup still answers.
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &["122639"]));
        let registry = ProviderRegistry::new(vec![amfi], Arc::new(MockResolver));
        assert_eq!(
            symbols(&registry.search("INF879O01027").await.unwrap()),
            vec!["122639"]
        );
    }

    #[tokio::test]
    async fn search_survives_a_failed_lookup() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["0P0000YWL1.BO"]));
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &[]).failing());
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![yahoo, amfi.clone()];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));

        let results = registry.search("INF879O01027").await.unwrap();

        assert_eq!(symbols(&results), vec!["0P0000YWL1.BO"]);
        assert_eq!(amfi.searches(), 1);

        // With nothing found anywhere, the search still fails.
        let empty = Arc::new(SearchProvider::new("YAHOO", 1, false, &[]));
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &[]).failing());
        let providers: Vec<Arc<dyn MarketDataProvider>> = vec![empty, amfi];
        let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
        assert!(registry.search("INF879O01027").await.is_err());
    }

    #[tokio::test]
    async fn search_lookup_circuit_breaks_only_for_penalizing_errors() {
        for times_out in [false, true] {
            let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["0P0000YWL1.BO"]));
            let mut amfi = SearchProvider::new("AMFI", 15, true, &[]).failing();
            amfi.times_out = times_out;
            let amfi = Arc::new(amfi);
            let providers: Vec<Arc<dyn MarketDataProvider>> = vec![yahoo, amfi.clone()];
            let registry = ProviderRegistry::new(providers, Arc::new(MockResolver));
            // Keep Yahoo's token waits out of this circuit-breaker check.
            registry.rate_limiter.configure(
                &Cow::Borrowed("YAHOO"),
                RateLimitConfig {
                    burst_capacity: 6.0,
                    ..Default::default()
                },
            );

            for attempt in 1..=6 {
                let results = registry.search("INF879O01027").await.unwrap();
                assert_eq!(symbols(&results), vec!["0P0000YWL1.BO"]);
                let expected_calls = if times_out { attempt.min(5) } else { attempt };
                assert_eq!(amfi.searches(), expected_calls);
                assert_eq!(
                    registry.is_circuit_open(&Cow::Borrowed("AMFI")),
                    times_out && attempt >= 5
                );
            }
        }
    }

    #[tokio::test]
    async fn lookups_take_no_rate_limit_token() {
        // An import searches row after row; a lookup waiting for its provider's
        // one token a minute would stall it.
        let amfi = Arc::new(SearchProvider::new("AMFI", 15, true, &["122639"]));
        let registry = ProviderRegistry::new(vec![amfi.clone()], Arc::new(MockResolver));

        let searches = async {
            for _ in 0..5 {
                registry.search("INF879O01027").await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(5), searches)
            .await
            .expect("lookups should not wait for rate-limit tokens");
        assert_eq!(amfi.searches(), 5);
    }
    fn moex_search_provider(symbols: &[&str]) -> SearchProvider {
        let mut provider = SearchProvider::new("MOEX", 14, false, symbols);
        provider.coverage = Coverage::moex();
        for result in &mut provider.results {
            result.exchange_mic = Some("MISX".to_string());
        }
        provider
    }

    #[tokio::test]
    async fn search_merges_scoped_listings_without_changing_general_fallback_order() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["HYDR"]));
        let fallback = Arc::new(SearchProvider::new("FALLBACK", 2, false, &["OTHER"]));
        let moex = Arc::new(moex_search_provider(&["HYDR"]));
        let registry = ProviderRegistry::new(
            vec![moex.clone(), fallback.clone(), yahoo],
            Arc::new(MockResolver),
        );
        let results = registry.search("HYDR").await.unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].data_source.as_deref(), Some("YAHOO"));
        assert_eq!(results[1].exchange_mic.as_deref(), Some("MISX"));
        assert_eq!(fallback.searches(), 0);
        assert_eq!(moex.searches(), 1);
    }

    #[tokio::test]
    async fn scoped_search_failure_is_isolated_and_scoped_only_search_works() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["AAPL"]));
        let moex = Arc::new(moex_search_provider(&[]).failing());
        let registry = ProviderRegistry::new(vec![yahoo, moex], Arc::new(MockResolver));
        assert_eq!(
            symbols(&registry.search("AAPL").await.unwrap()),
            vec!["AAPL"]
        );
        let moex = Arc::new(moex_search_provider(&["AFLT"]));
        let registry = ProviderRegistry::new(vec![moex], Arc::new(MockResolver));
        assert_eq!(
            symbols(&registry.search("AFLT").await.unwrap()),
            vec!["AFLT"]
        );
    }

    #[tokio::test]
    async fn slow_scoped_search_backs_off_without_penalizing_quote_sync() {
        let yahoo = Arc::new(SearchProvider::new("YAHOO", 1, false, &["AAPL"]));
        let mut moex = moex_search_provider(&[]);
        moex.delay = exchange_search_timeout() * 10;
        let moex = Arc::new(moex);
        let mut registry = ProviderRegistry::new(vec![yahoo, moex.clone()], Arc::new(MockResolver));
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                failure_threshold: 1,
                ..Default::default()
            });
        registry.rate_limiter.configure(
            &Cow::Borrowed("YAHOO"),
            RateLimitConfig {
                requests_per_minute: 6000,
                burst_capacity: 2.0,
            },
        );
        let results = tokio::time::timeout(
            exchange_search_timeout() + Duration::from_secs(1),
            registry.search("AAPL"),
        )
        .await
        .expect("slow supplementary provider must not hold the general result for its HTTP timeout")
        .unwrap();
        assert_eq!(symbols(&results), vec!["AAPL"]);
        assert_eq!(moex.searches(), 1);
        assert!(!registry.is_circuit_open(&Cow::Borrowed("MOEX")));
        assert!(registry.is_circuit_open(&search_circuit_id("MOEX")));
        let results = tokio::time::timeout(Duration::from_millis(100), registry.search("AAPL"))
            .await
            .expect("an open search circuit must return the healthy general result immediately")
            .unwrap();
        assert_eq!(symbols(&results), vec!["AAPL"]);
        assert_eq!(moex.searches(), 1);
    }

    #[tokio::test]
    async fn scoped_search_waits_for_tokens_without_dropping_sequential_import_candidates() {
        let moex = Arc::new(moex_search_provider(&["HYDR"]));
        let registry = ProviderRegistry::new(vec![moex.clone()], Arc::new(MockResolver));
        registry.rate_limiter.configure(
            &Cow::Borrowed("MOEX"),
            RateLimitConfig {
                requests_per_minute: 6000,
                burst_capacity: 1.0,
            },
        );
        for _ in 0..5 {
            assert_eq!(
                symbols(&registry.search("HYDR").await.unwrap()),
                vec!["HYDR"]
            );
        }
        assert_eq!(moex.searches(), 5);
    }

    #[tokio::test]
    async fn scoped_search_token_wait_timeout_does_not_open_search_circuit() {
        let moex = Arc::new(moex_search_provider(&["HYDR"]));
        let mut registry = ProviderRegistry::new(vec![moex.clone()], Arc::new(MockResolver));
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                failure_threshold: 1,
                ..Default::default()
            });
        registry.rate_limiter.configure(
            &Cow::Borrowed("MOEX"),
            RateLimitConfig {
                requests_per_minute: 1,
                burst_capacity: 1.0,
            },
        );
        assert!(registry.rate_limiter.try_acquire(&Cow::Borrowed("MOEX")));

        assert!(matches!(
            registry.search("HYDR").await,
            Err(MarketDataError::Timeout { .. })
        ));
        assert_eq!(moex.searches(), 0);
        assert!(!registry.is_circuit_open(&search_circuit_id("MOEX")));
        assert!(!registry.is_circuit_open(&Cow::Borrowed("MOEX")));
    }

    #[tokio::test]
    async fn scoped_search_token_wait_and_request_share_one_timeout_budget() {
        let mut moex = moex_search_provider(&[]);
        moex.delay = exchange_search_timeout() * 10;
        let moex = Arc::new(moex);
        let mut registry = ProviderRegistry::new(vec![moex.clone()], Arc::new(MockResolver));
        registry.circuit_breaker =
            CircuitBreaker::with_config(crate::registry::circuit_breaker::CircuitBreakerConfig {
                failure_threshold: 1,
                ..Default::default()
            });
        registry.rate_limiter.configure(
            &Cow::Borrowed("MOEX"),
            RateLimitConfig {
                requests_per_minute: 60,
                burst_capacity: 1.0,
            },
        );
        assert!(registry.rate_limiter.try_acquire(&Cow::Borrowed("MOEX")));

        // Acquiring the next token takes one second. A fresh two-second
        // request timeout would exceed this bound; the shared budget does not.
        let result = tokio::time::timeout(
            exchange_search_timeout() + Duration::from_millis(500),
            registry.search("HYDR"),
        )
        .await
        .expect("token waiting must not extend the overall search budget");
        assert!(matches!(result, Err(MarketDataError::Timeout { .. })));
        assert_eq!(moex.searches(), 1);
        assert!(registry.is_circuit_open(&search_circuit_id("MOEX")));
        assert!(!registry.is_circuit_open(&Cow::Borrowed("MOEX")));
    }
}
