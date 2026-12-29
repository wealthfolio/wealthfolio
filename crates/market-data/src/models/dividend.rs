//! Dividend event data returned by market data providers.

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
