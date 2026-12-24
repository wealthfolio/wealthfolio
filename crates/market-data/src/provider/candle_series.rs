//! Daily OHLCV responses with TradingView-style parallel arrays.

use chrono::DateTime;
use rust_decimal::Decimal;
use serde::Deserialize;

use crate::models::Quote;

#[derive(Debug, Deserialize)]
pub(crate) struct CandleSeries {
    pub s: String,
    pub t: Option<Vec<Option<i64>>>,
    pub c: Option<Vec<Option<f64>>>,
    pub o: Option<Vec<Option<f64>>>,
    pub h: Option<Vec<Option<f64>>>,
    pub l: Option<Vec<Option<f64>>>,
    pub v: Option<Vec<Option<f64>>>,
}

impl CandleSeries {
    /// Keep values paired by index, even when optional fields are null or
    /// absent. Never manufacture a timestamp for a historical close.
    /// Prices quoted per 100 nominal use a divisor of 100; volume is unscaled.
    pub fn quotes(&self, source: &str, currency: &str, price_divisor: f64) -> Vec<Quote> {
        let at = |values: &Option<Vec<Option<f64>>>, i: usize| {
            values.as_ref()?.get(i).copied().flatten()
        };
        let scaled =
            |values, i| at(values, i).and_then(|v| Decimal::try_from(v / price_divisor).ok());
        let mut quotes: Vec<_> = self
            .t
            .as_deref()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(i, ts)| {
                let timestamp = DateTime::from_timestamp((*ts).filter(|ts| *ts > 0)?, 0)?;
                Some(Quote {
                    timestamp,
                    close: scaled(&self.c, i)?,
                    open: scaled(&self.o, i),
                    high: scaled(&self.h, i),
                    low: scaled(&self.l, i),
                    volume: at(&self.v, i).and_then(|v| Decimal::try_from(v).ok()),
                    currency: currency.to_owned(),
                    source: source.to_owned(),
                })
            })
            .collect();
        quotes.sort_by_key(|quote| quote.timestamp);
        quotes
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
            "s":"ok","t":[1704240000,null,1704067200,0,9223372036854775807,1704153600],
            "c":[99.5,100,98.5,101,102,null],"o":[99,null,98],
            "h":[100,101,99],"l":[98,99,97],"v":[200,null,100]
        }"#,
        )
        .unwrap();
        let quotes = body.quotes("EXCHANGE", "USD", 100.0);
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
    fn missing_or_null_arrays_do_not_create_quotes() {
        for raw in [
            r#"{"s":"no_data"}"#,
            r#"{"s":"ok","c":[42],"t":null}"#,
            r#"{"s":"ok","c":null,"t":[1704067200]}"#,
        ] {
            let body: CandleSeries = serde_json::from_str(raw).unwrap();
            assert!(body.quotes("EXCHANGE", "ARS", 1.0).is_empty());
        }
    }
}
