//! Dividend event data returned by market data providers.

use chrono::NaiveDate;

/// A cash dividend event from a market data provider.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DividendEvent {
    /// Cash paid per share, in `currency` when it is known.
    pub amount: f64,
    pub date: i64, // unix seconds
    /// Currency of `amount`, which can be a minor unit such as `GBp` (pence).
    /// `None` when the provider does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

/// A dividend that is announced but not paid yet, as far as a provider knows it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingDividend {
    /// Can be past: a dividend is paid days or weeks after it.
    pub ex_date: NaiveDate,
    pub payment_date: Option<NaiveDate>,
    /// Cash paid per share, in `currency` when it is known.
    pub amount: Option<f64>,
    /// Currency of `amount`, which can be a minor unit such as `GBp` (pence).
    pub currency: Option<String>,
}

impl UpcomingDividend {
    /// Whether it is still to be paid on `today`. Without a payment date, it
    /// counts until its ex-date.
    pub fn is_due(&self, today: NaiveDate) -> bool {
        self.payment_date.unwrap_or(self.ex_date) >= today
    }
}
