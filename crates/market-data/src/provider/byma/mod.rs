//! End-of-day quotes from BYMA's public chart endpoint (XBUE).
//!
//! This endpoint is undocumented and the provider is opt-in. It returns daily
//! closes for the exact local ticker in the 24HS settlement series, not live
//! executable quotes or security metadata. Bonds are out of scope.

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use reqwest::Client;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::time::Duration;

use crate::errors::MarketDataError;
use crate::models::{Coverage, InstrumentKind, ProviderInstrument, Quote, QuoteContext};
use crate::provider::candle_series::CandleSeries;
use crate::provider::{MarketDataProvider, ProviderCapabilities, RateLimit};

const ID: &str = "BYMA";
const MIC: &str = "XBUE";
const HISTORY_URL: &str =
    "https://open.bymadata.com.ar/vanoms-be-core/rest/api/bymadata/free/chart/historical-series/history";

fn provider_error(message: impl Into<String>) -> MarketDataError {
    MarketDataError::ProviderError {
        provider: ID.to_string(),
        message: message.into(),
    }
}

fn parse_chart(
    chart: CandleSeries,
    currency: &str,
    first: NaiveDate,
    last: NaiveDate,
) -> Result<Vec<Quote>, MarketDataError> {
    if chart.s == "no_data" {
        return Err(MarketDataError::NoDataForRange);
    }
    if chart.s != "ok" {
        return Err(provider_error("Unexpected BYMA chart response"));
    }

    let mut quotes = BTreeMap::new();
    for quote in chart.quotes(ID, currency, 1.0)? {
        let date = quote.timestamp.date_naive();
        if (first..=last).contains(&date) && quote.close > Decimal::ZERO {
            // Claim only daily closes, not possibly synthetic OHLC or live data.
            quotes.insert(
                date,
                Quote::new(quote.timestamp, quote.close, quote.currency, quote.source),
            );
        }
    }
    if quotes.is_empty() {
        return Err(MarketDataError::NoDataForRange);
    }
    Ok(quotes.into_values().collect())
}

pub struct BymaProvider {
    client: Client,
}

impl Default for BymaProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl BymaProvider {
    pub fn new() -> Self {
        Self {
            client: crate::provider::http_client_builder()
                .build()
                .unwrap_or_else(|_| wealthfolio_http::client()),
        }
    }
}

#[async_trait]
impl MarketDataProvider for BymaProvider {
    fn id(&self) -> &'static str {
        ID
    }

    fn priority(&self) -> u8 {
        0
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            instrument_kinds: &[InstrumentKind::Equity],
            coverage: Coverage {
                equity_mic_allow: Some(&[MIC]),
                allow_unknown_mic: false,
                ..Coverage::default()
            },
            supports_latest: true, // Latest available daily close, not intraday.
            supports_historical: true,
            supports_search: false,
            supports_profile: false,
            supports_dividends: false,
            supports_upcoming_dividends: false,
        }
    }

    // The chart endpoint has a finite, undocumented retention window.
    // Backfills may merge partial history, but must not erase existing prices.
    fn supports_history_replacement(&self) -> bool {
        false
    }

    fn rate_limit(&self) -> RateLimit {
        RateLimit {
            requests_per_minute: 30,
            max_concurrency: 1,
            min_delay: Duration::from_secs(2),
        }
    }

    async fn get_latest_quote(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
    ) -> Result<Quote, MarketDataError> {
        let now = Utc::now();
        self.get_historical_quotes(context, instrument, now - ChronoDuration::days(14), now)
            .await?
            .pop()
            .ok_or(MarketDataError::NoDataForRange)
    }

    async fn get_historical_quotes(
        &self,
        context: &QuoteContext,
        instrument: ProviderInstrument,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<Quote>, MarketDataError> {
        // Also enforce scope here because explicit provider symbol overrides
        // run before the normal resolver.
        if !self.capabilities().supports_instrument(&context.instrument) {
            return Err(MarketDataError::ResolutionFailed {
                provider: ID.to_string(),
            });
        }
        // The chart does not return currency. The asset must identify the exact
        // local trading line and supply its quote currency; do not guess from a
        // ticker suffix (e.g. GLD itself ends in D).
        let currency = context
            .currency_hint
            .as_deref()
            .filter(|ccy| matches!(*ccy, "ARS" | "USD"))
            .ok_or_else(|| provider_error("BYMA requires an ARS or USD quote currency"))?;
        let ticker = instrument.to_symbol_string();
        if ticker.is_empty()
            || !ticker
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(provider_error("Invalid BYMA listing ticker"));
        }

        let (first, last) = (start.date_naive(), end.date_naive());
        if first > last {
            return Err(MarketDataError::NoDataForRange);
        }
        let seconds =
            |date: NaiveDate| date.and_hms_opt(0, 0, 0).map(|dt| dt.and_utc().timestamp());
        let from = seconds(first).ok_or(MarketDataError::NoDataForRange)?;
        // Request to midnight after the inclusive end date, then filter bars.
        let to = last
            .succ_opt()
            .and_then(seconds)
            .ok_or(MarketDataError::NoDataForRange)?;
        let response = self
            .client
            .get(HISTORY_URL)
            .query(&[
                ("symbol", format!("{ticker} 24HS")),
                ("resolution", "D".to_string()),
                ("from", from.to_string()),
                ("to", to.to_string()),
            ])
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(MarketDataError::RateLimited {
                provider: ID.to_string(),
            });
        }
        let chart = response.error_for_status()?.json::<CandleSeries>().await?;
        parse_chart(chart, currency, first, last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::{ResolutionSource, ResolverChain, SymbolResolver};
    use rust_decimal_macros::dec;
    use std::sync::Arc;

    fn chart(json: &str) -> CandleSeries {
        serde_json::from_str(json).unwrap()
    }

    #[tokio::test]
    async fn only_xbue_equities_resolve_and_fetch() {
        use crate::models::InstrumentId;
        let mut context = QuoteContext {
            instrument: InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: Some("XBUE".into()),
            },
            identifiers: Default::default(),
            overrides: None,
            currency_hint: Some("ARS".into()),
            preferred_provider: None,
            bond_metadata: None,
            custom_provider_code: None,
        };
        let resolver = ResolverChain::new();
        let provider_id = ID.into();
        let provider = BymaProvider::new();
        let resolved = resolver.resolve(&provider_id, &context).unwrap();
        assert_eq!(resolved.instrument.to_symbol_string(), "AAPL");
        assert_eq!(resolved.source, ResolutionSource::Rules);
        let registry = crate::registry::ProviderRegistry::new(
            vec![Arc::new(BymaProvider::new())],
            Arc::new(ResolverChain::new()),
        );
        context.preferred_provider = Some(ID.into());
        assert!(matches!(
            registry.fetch_upcoming_dividends(&context).await,
            Err(MarketDataError::NoProvidersAvailable)
        ));
        assert!(matches!(
            registry
                .fetch_quotes_for_reset(&context, Utc::now(), Utc::now())
                .await,
            Err(MarketDataError::NotSupported { .. })
        ));
        context.preferred_provider = None;
        for instrument in [
            InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: Some("XNAS".into()),
            },
            InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic: None,
            },
            InstrumentId::Bond {
                isin: Arc::from("AR0123456789"),
            },
        ] {
            context.instrument = instrument;
            assert!(!provider
                .capabilities()
                .supports_instrument(&context.instrument));
            let explicit_symbol = ProviderInstrument::EquitySymbol {
                symbol: Arc::from("AAPL"),
            };
            assert!(matches!(
                provider
                    .get_historical_quotes(&context, explicit_symbol, Utc::now(), Utc::now())
                    .await,
                Err(MarketDataError::ResolutionFailed { .. })
            ));
        }
    }

    #[test]
    fn daily_closes_preserve_currency_price_and_date() {
        let sample =
            r#"{"s":"ok","t":[1767582000,1767322800],"c":[2.85,2.78],"o":[0,0],"v":[10,null]}"#;
        let first = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let last = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let quotes = parse_chart(chart(sample), "USD", first, last).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].timestamp.date_naive(), first);
        assert_eq!(quotes[0].close, dec!(2.78));
        assert_eq!(quotes[1].close, dec!(2.85));
        assert_eq!(quotes[1].currency, "USD");
        assert_eq!(quotes[1].source, "BYMA");
        assert!(quotes[1].open.is_none());
        assert!(quotes[1].volume.is_none());
    }

    #[test]
    fn empty_invalid_and_out_of_range_responses_do_not_produce_prices() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        for sample in [
            r#"{"s":"no_data"}"#,
            r#"{"s":"ok","t":[1767322800],"c":[]}"#,
            r#"{"s":"ok","t":[1767322800],"c":[0]}"#,
            r#"{"s":"ok","t":[1767582000],"c":[85.2]}"#,
        ] {
            assert!(parse_chart(chart(sample), "USD", day, day).is_err());
        }
    }
}
