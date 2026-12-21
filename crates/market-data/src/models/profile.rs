use serde::{Deserialize, Serialize};

/// Optional provider-sourced bond terms. Missing fields remain unknown.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BondProfile {
    pub isin: Option<String>,
    pub treasury_type: Option<String>,
    pub coupon_rate: Option<rust_decimal::Decimal>,
    pub maturity_date: Option<chrono::NaiveDate>,
    pub face_value: Option<rust_decimal::Decimal>,
    pub coupon_frequency: Option<String>,
}

/// Asset profile data from market data providers
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AssetProfile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bond: Option<BondProfile>,
    /// Provider that supplied this profile (e.g., "YAHOO", "ALPHA_VANTAGE")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,

    /// Company/asset name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// Asset/quote type from provider (e.g., "EQUITY", "ETF", "CRYPTOCURRENCY")
    /// Used to determine AssetKind during enrichment
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_type: Option<String>,

    /// Trading currency the provider reports for the listing it matched.
    ///
    /// Lets a caller confirm the provider answered for the instrument that was
    /// asked for. Yahoo's also settles pounds or pence for a new London asset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,

    /// Provider-native exchange code for the listing it matched (Yahoo's "NEO",
    /// "NGM", ...). Same purpose as `currency`: confirmation, not storage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exchange: Option<String>,

    /// Business sector (e.g., "Technology") - single sector for stocks
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sector: Option<String>,

    /// Sector weightings as a JSON array for ETFs/Mutual Funds.
    /// Providers normalize units to fractions: 1.0 = 100%. Values may exceed 1.0.
    /// Format: [{"name": "Technology", "weight": 0.30}, {"name": "Healthcare", "weight": 0.15}]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sectors: Option<String>,

    /// Asset-class allocation as a JSON array for ETFs/Mutual Funds.
    /// Providers normalize units to fractions: 1.0 = 100%. Values may exceed 1.0.
    /// Format: [{"name": "stock", "weight": 0.60}, {"name": "bond", "weight": 0.35}]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_allocation: Option<String>,

    /// Industry within sector (e.g., "Consumer Electronics")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub industry: Option<String>,

    /// Company website URL
    #[serde(skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,

    /// Business description
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,

    /// Country of domicile (ISO 3166-1 alpha-2).
    ///
    /// Providers send display names — Yahoo `"United States"`, Alpha Vantage
    /// `"USA"` — and normalise them through
    /// [`to_iso_alpha2`](super::to_iso_alpha2) on the way out. A spelling that
    /// resolves to nothing is carried through unchanged rather than dropped, so
    /// a consumer should read anything longer than two characters as a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,

    /// Number of full-time employees
    #[serde(skip_serializing_if = "Option::is_none")]
    pub employees: Option<u64>,

    /// Logo URL
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_url: Option<String>,

    /// Market capitalization
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market_cap: Option<f64>,

    /// Price-to-earnings ratio
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pe_ratio: Option<f64>,

    /// Dividend yield (as decimal, e.g., 0.025 for 2.5%)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dividend_yield: Option<f64>,

    /// 52-week high price
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week_52_high: Option<f64>,

    /// 52-week low price
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week_52_low: Option<f64>,

    /// ISIN (International Securities Identification Number)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isin: Option<String>,
}

impl AssetProfile {
    /// Create a new empty asset profile
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a profile with basic info
    pub fn with_name(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    /// Set the sector
    pub fn sector(mut self, sector: impl Into<String>) -> Self {
        self.sector = Some(sector.into());
        self
    }

    /// Set the industry
    pub fn industry(mut self, industry: impl Into<String>) -> Self {
        self.industry = Some(industry.into());
        self
    }

    /// Set the country
    pub fn country(mut self, country: impl Into<String>) -> Self {
        self.country = Some(country.into());
        self
    }

    /// Set the ISIN
    pub fn isin(mut self, isin: impl Into<String>) -> Self {
        self.isin = Some(isin.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_profile_builder() {
        let profile = AssetProfile::with_name("Apple Inc.")
            .sector("Technology")
            .industry("Consumer Electronics")
            .country("US");

        assert_eq!(profile.name, Some("Apple Inc.".to_string()));
        assert_eq!(profile.sector, Some("Technology".to_string()));
        assert_eq!(profile.industry, Some("Consumer Electronics".to_string()));
        assert_eq!(profile.country, Some("US".to_string()));
    }

    #[test]
    fn test_asset_profile_serialization() {
        let profile = AssetProfile {
            name: Some("Test Company".to_string()),
            sector: Some("Technology".to_string()),
            ..Default::default()
        };

        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains("Test Company"));
        assert!(json.contains("Technology"));
        // Optional None fields should not be serialized
        assert!(!json.contains("website"));
    }
}
