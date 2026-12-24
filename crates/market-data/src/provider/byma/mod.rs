//! End-of-day quotes from BYMA's public chart endpoint (XBUE).
//!
//! This endpoint is undocumented and the provider is opt-in. It returns daily
//! closes for the exact local ticker in the 24HS settlement series, not live
//! executable quotes or security metadata. Bond quotes are per 100 nominal.

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use reqwest::Client;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

use crate::errors::MarketDataError;
use crate::models::{
    Coverage, InstrumentId, InstrumentKind, ProviderInstrument, Quote, QuoteContext,
};
use crate::provider::{MarketDataProvider, ProviderCapabilities, RateLimit};

const ID: &str = "BYMA";
const MIC: &str = "XBUE";
const HISTORY_URL: &str =
    "https://open.bymadata.com.ar/vanoms-be-core/rest/api/bymadata/free/chart/historical-series/history";

/// Bonds' canonical identifier may be an ISIN, so use their separate listing
/// ticker and MIC. Never guess the exchange from an ISIN, currency or ticker.
pub(crate) fn listing(context: &QuoteContext) -> Option<&str> {
    match &context.instrument {
        InstrumentId::Equity { ticker, mic } if mic.as_deref() == Some(MIC) => Some(ticker),
        InstrumentId::Bond { .. } if context.identifiers.exchange_mic.as_deref() == Some(MIC) => {
            context.identifiers.listing_symbol.as_deref()
        }
        _ => None,
    }
}

fn provider_error(message: impl Into<String>) -> MarketDataError {
    MarketDataError::ProviderError {
        provider: ID.to_string(),
        message: message.into(),
    }
}

#[derive(Deserialize)]
struct Chart {
    s: String,
    #[serde(default)]
    t: Vec<i64>,
    #[serde(default)]
    c: Vec<Option<Decimal>>,
}

fn parse_chart(
    chart: Chart,
    currency: &str,
    bond: bool,
    first: NaiveDate,
    last: NaiveDate,
) -> Result<Vec<Quote>, MarketDataError> {
    if chart.s == "no_data" {
        return Err(MarketDataError::NoDataForRange);
    }
    if chart.s != "ok" || chart.t.len() != chart.c.len() {
        return Err(provider_error("Unexpected BYMA chart response"));
    }

    let mut quotes = BTreeMap::new();
    for (seconds, close) in chart.t.into_iter().zip(chart.c) {
        let (Some(timestamp), Some(close)) = (DateTime::from_timestamp(seconds, 0), close) else {
            continue;
        };
        let date = timestamp.date_naive();
        if !(first..=last).contains(&date) || close <= Decimal::ZERO {
            continue;
        }
        let close = if bond {
            close / Decimal::from(100)
        } else {
            close
        };
        // Charts can contain zero/missing OHLC even with a close. We only
        // claim the actual daily closing price, not synthetic OHLC or live data.
        quotes.insert(
            date,
            Quote::new(timestamp, close, currency.to_string(), ID.to_string()),
        );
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
            instrument_kinds: &[InstrumentKind::Equity, InstrumentKind::Bond],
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
        }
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
        if listing(context).is_none() {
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
        let chart = response.error_for_status()?.json::<Chart>().await?;
        parse_chart(
            chart,
            currency,
            matches!(context.instrument, InstrumentId::Bond { .. }),
            first,
            last,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::{ResolverChain, SymbolResolver};
    use rust_decimal_macros::dec;
    use std::sync::Arc;

    fn chart(json: &str) -> Chart {
        serde_json::from_str(json).unwrap()
    }

    #[tokio::test]
    async fn exchange_scope_and_bond_listing_are_required_even_with_an_override() {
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
        assert!(provider
            .capabilities()
            .supports_instrument(&context.instrument));
        assert_eq!(
            resolver
                .resolve(&provider_id, &context)
                .unwrap()
                .instrument
                .to_symbol_string(),
            "AAPL"
        );
        for mic in [Some("XNAS".into()), None] {
            context.instrument = InstrumentId::Equity {
                ticker: Arc::from("AAPL"),
                mic,
            };
            assert!(!provider
                .capabilities()
                .supports_instrument(&context.instrument));
            assert!(resolver.resolve(&provider_id, &context).is_err());
        }
        context.instrument = InstrumentId::Bond {
            isin: Arc::from("AR0123456789"),
        };
        assert!(resolver.resolve(&provider_id, &context).is_err());
        context.identifiers.exchange_mic = Some("XBUE".into());
        context.identifiers.listing_symbol = Some("AO28D".into());
        assert_eq!(
            resolver
                .resolve(&provider_id, &context)
                .unwrap()
                .instrument
                .to_symbol_string(),
            "AO28D"
        );
        context.identifiers.exchange_mic = None;
        let resolved_override = ProviderInstrument::EquitySymbol {
            symbol: Arc::from("AO28D"),
        };
        assert!(matches!(
            provider
                .get_historical_quotes(&context, resolved_override, Utc::now(), Utc::now())
                .await,
            Err(MarketDataError::ResolutionFailed { .. })
        ));
    }

    #[test]
    fn closing_prices_preserve_currency_date_and_nominal_units() {
        let sample = r#"{"s":"ok","t":[1767582000,1767322800],"c":[85.2,84.5]}"#;
        let first = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let last = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let quotes = parse_chart(chart(sample), "USD", true, first, last).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].timestamp.date_naive(), first);
        assert_eq!(quotes[0].close, dec!(0.845));
        assert_eq!(quotes[1].close, dec!(0.852));
        assert_eq!(quotes[1].currency, "USD");
        assert_eq!(quotes[1].source, "BYMA");
        let shares = parse_chart(chart(sample), "ARS", false, first, last).unwrap();
        assert_eq!(shares[1].close, dec!(85.2));
        assert_eq!(shares[1].currency, "ARS");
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
            assert!(parse_chart(chart(sample), "USD", true, day, day).is_err());
        }
    }
}
