//! Daily OHLCV responses with TradingView-style parallel arrays.

use chrono::DateTime;
use rust_decimal::Decimal;
use serde::Deserialize;

use crate::errors::MarketDataError;
use crate::models::Quote;

/// Keep the upstream providers' nullability contracts: Finnhub and
/// MarketData.app return numeric arrays, while Börse Frankfurt permits nulls.
#[derive(Debug, Deserialize)]
pub(crate) struct CandleSeries<T = Option<f64>> {
    pub s: String,
    pub t: Option<Vec<i64>>,
    pub c: Option<Vec<T>>,
    pub o: Option<Vec<T>>,
    pub h: Option<Vec<T>>,
    pub l: Option<Vec<T>>,
    pub v: Option<Vec<T>>,
}

impl<T: Copy + Into<Option<f64>>> CandleSeries<T> {
    /// Keep values paired by index. Reject malformed date/close alignment
    /// instead of silently treating a partial response as replacement history.
    /// Prices quoted per 100 nominal use a divisor of 100; volume is unscaled.
    pub fn quotes(
        &self,
        source: &str,
        currency: &str,
        price_divisor: f64,
    ) -> Result<Vec<Quote>, MarketDataError> {
        let invalid = || MarketDataError::ProviderError {
            provider: source.to_owned(),
            message: "Malformed historical candle series".into(),
        };
        let timestamps = self.t.as_deref().unwrap_or_default();
        let closes = self.c.as_deref().unwrap_or_default();
        if timestamps.len() != closes.len() {
            return Err(invalid());
        }
        let at = |values: &Option<Vec<T>>, i: usize| values.as_ref()?.get(i).copied()?.into();
        let scaled = |v| Decimal::try_from(v / price_divisor).ok();
        let mut quotes = Vec::with_capacity(timestamps.len());
        for (i, ts) in timestamps.iter().enumerate() {
            let timestamp = DateTime::from_timestamp(*ts, 0).ok_or_else(invalid)?;
            // A genuinely absent close is permitted only for providers with
            // nullable price arrays; do not manufacture a zero.
            let Some(close) = closes[i].into() else {
                continue;
            };
            let close = scaled(close).ok_or_else(invalid)?;
            quotes.push(Quote {
                timestamp,
                close,
                open: at(&self.o, i).and_then(scaled),
                high: at(&self.h, i).and_then(scaled),
                low: at(&self.l, i).and_then(scaled),
                volume: at(&self.v, i).and_then(|v| Decimal::try_from(v).ok()),
                currency: currency.to_owned(),
                source: source.to_owned(),
            });
        }
        quotes.sort_by_key(|quote| quote.timestamp);
        Ok(quotes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn sparse_unsorted_bars_keep_their_dates_and_fields() {
        let body: CandleSeries = serde_json::from_str(
            r#"{
            "s":"ok","t":[1704240000,1704067200,1704153600],
            "c":[99.5,98.5,null],"o":[99,98],
            "h":[100,99],"l":[98,97],"v":[200,100,null]
        }"#,
        )
        .unwrap();
        let quotes = body.quotes("EXCHANGE", "USD", 100.0).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].timestamp.timestamp(), 1704067200);
        assert_eq!(quotes[0].close, dec!(0.985));
        assert_eq!(quotes[0].open, Some(dec!(0.98)));
        assert_eq!(quotes[0].high, Some(dec!(0.99)));
        assert_eq!(quotes[0].low, Some(dec!(0.97)));
        assert_eq!(quotes[0].volume, Some(dec!(100)));
        assert_eq!(quotes[1].timestamp.timestamp(), 1704240000);
        assert_eq!(quotes[1].close, dec!(0.995));
        assert_eq!(quotes[1].currency, "USD");
        assert_eq!(quotes[1].source, "EXCHANGE");
    }

    #[test]
    fn malformed_series_rejected_before_producing_partial_history() {
        for raw in [
            r#"{"s":"ok","c":[42],"t":null}"#,
            r#"{"s":"ok","c":null,"t":[1704067200]}"#,
            r#"{"s":"ok","c":[42,43],"t":[1704067200,9223372036854775807]}"#,
            r#"{"s":"ok","c":[42,43],"t":[1704067200]}"#,
        ] {
            let body: CandleSeries = serde_json::from_str(raw).unwrap();
            assert!(body.quotes("EXCHANGE", "ARS", 1.0).is_err());
        }
        assert!(serde_json::from_str::<CandleSeries>(
            r#"{"s":"ok","c":[42,43],"t":[1704067200,null]}"#
        )
        .is_err());
        assert!(serde_json::from_str::<CandleSeries<f64>>(
            r#"{"s":"ok","c":[42,null],"t":[1704067200,1704153600]}"#
        )
        .is_err());
        let empty: CandleSeries = serde_json::from_str(r#"{"s":"no_data"}"#).unwrap();
        assert!(empty.quotes("EXCHANGE", "ARS", 1.0).unwrap().is_empty());
    }

    #[test]
    fn historical_dates_before_unix_epoch_are_valid() {
        let body: CandleSeries<f64> =
            serde_json::from_str(r#"{"s":"ok","c":[42],"t":[-86400]}"#).unwrap();
        let quotes = body.quotes("EXCHANGE", "USD", 1.0).unwrap();
        assert_eq!(quotes[0].timestamp.timestamp(), -86400);
    }
}
