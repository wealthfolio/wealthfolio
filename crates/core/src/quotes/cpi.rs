use super::MarketDataError;
use chrono::{Datelike, NaiveDate};
use std::{collections::BTreeMap, time::Duration};

/// Monthly index levels keyed by YYYY-MM, independent of provider and base year.
pub type MonthlyIndex = BTreeMap<String, f64>;

pub(super) async fn fetch_us_cpi() -> Result<MonthlyIndex, MarketDataError> {
    let budget = &wealthfolio_http::timeouts::policy().provider;
    let mut response = wealthfolio_http::client_builder()
        .user_agent(concat!(
            "Wealthfolio/",
            env!("CARGO_PKG_VERSION"),
            " (+https://wealthfolio.app)"
        ))
        .connect_timeout(Duration::from_millis(budget.connect_ms))
        .timeout(Duration::from_millis(budget.request_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .get("https://fred.stlouisfed.org/graph/fredgraph.csv?id=CPIAUCSL")
        .header(reqwest::header::ACCEPT, "text/csv, application/csv, */*")
        .send()
        .await?
        .error_for_status()?;
    let mut csv = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if csv.len() + chunk.len() > 256 * 1024 {
            return Err(MarketDataError::InvalidData(
                "Oversized CPI response".into(),
            ));
        }
        csv.extend_from_slice(&chunk);
    }
    parse_us_cpi(&csv)
}

fn parse_us_cpi(bytes: &[u8]) -> Result<MonthlyIndex, MarketDataError> {
    let invalid = || MarketDataError::ParsingError("Invalid CPIAUCSL series".into());
    let mut reader = csv::Reader::from_reader(bytes);
    let headers = reader.headers().map_err(|_| invalid())?;
    if !headers.iter().eq(["observation_date", "CPIAUCSL"]) {
        return Err(invalid());
    }
    let mut levels = MonthlyIndex::new();
    for row in reader.deserialize::<(NaiveDate, String)>() {
        let (date, value) = row.map_err(|_| invalid())?;
        if value == "." || value.is_empty() {
            continue;
        }
        let level = value.parse::<f64>().map_err(|_| invalid())?;
        if date.day() != 1
            || !level.is_finite()
            || level <= 0.0
            || levels
                .insert(date.format("%Y-%m").to_string(), level)
                .is_some()
        {
            return Err(invalid());
        }
    }
    if levels.is_empty() {
        return Err(MarketDataError::NoData);
    }
    Ok(levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_months_without_inventing_missing_observations() {
        let levels = parse_us_cpi(b"observation_date,CPIAUCSL\r\n2025-01-01,310.25\r\n2025-02-01,.\r\n2025-03-01,\r\n2025-04-01,312").unwrap();
        assert_eq!(
            levels,
            MonthlyIndex::from([("2025-01".into(), 310.25), ("2025-04".into(), 312.)])
        );
    }

    #[test]
    fn rejects_unusable_series() {
        assert!(parse_us_cpi(b"observation_date,OTHER\n2025-01-01,123").is_err());
        for row in [
            "",
            "2025-01-01,.",
            "bad,123",
            "2025-01-02,10",
            "2025-01-01,0",
            "2025-01-01,NaN",
            "2025-01-01,1\n2025-01-01,2",
        ] {
            assert!(parse_us_cpi(format!("observation_date,CPIAUCSL\n{row}").as_bytes()).is_err());
        }
    }
}
