//! MCP-only setup for public, unauthenticated custom price feeds.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};
use wealthfolio_core::custom_provider::{
    public_source_credential, validate_public_source_url, CustomProviderWithSources,
    NewCustomProvider, NewCustomProviderSource, TestSourceRequest, TestSourceResult,
    UpdateCustomProvider, VALID_SOURCE_FORMATS, VALID_SOURCE_KINDS,
};
use wealthfolio_core::quotes::custom_scraper_provider::parse_date_in_timezone;

use crate::{
    env::AgentEnvironment,
    scope::AgentScope,
    tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    kind: String,
    format: String,
    url: String,
    price_path: String,
    date_path: Option<String>,
    date_format: Option<String>,
    date_timezone: Option<String>,
    currency_path: Option<String>,
    locale: Option<String>,
    credential_header: Option<String>,
}

impl Source {
    fn into_source(
        self,
        allow_placeholder: bool,
    ) -> Result<NewCustomProviderSource, AgentToolError> {
        validate_public_source_url(&self.url).map_err(invalid)?;
        if !VALID_SOURCE_KINDS.contains(&self.kind.as_str())
            || !VALID_SOURCE_FORMATS.contains(&self.format.as_str())
        {
            return Err(invalid("Choose a supported source kind and format"));
        }
        if self.price_path.trim().is_empty() {
            return Err(invalid("A price path is required"));
        }
        if self.credential_header.is_some() && !allow_placeholder {
            return Err(invalid(
                "Set credentials in Wealthfolio before testing this feed there",
            ));
        }
        let headers = self
            .credential_header
            .as_deref()
            .map(public_source_credential)
            .transpose()
            .map_err(invalid)?;
        Ok(NewCustomProviderSource {
            kind: self.kind,
            format: self.format,
            url: self.url,
            price_path: self.price_path,
            date_path: self.date_path,
            date_format: self.date_format,
            date_timezone: self.date_timezone,
            currency_path: self.currency_path,
            locale: self.locale,
            headers,
            public_only: true,
            ..Default::default()
        })
    }
}

fn sources(
    inputs: Vec<Source>,
    allow_placeholder: bool,
) -> Result<Vec<NewCustomProviderSource>, AgentToolError> {
    let mut kinds = std::collections::HashSet::new();
    if inputs.is_empty() || inputs.iter().any(|source| !kinds.insert(&source.kind)) {
        return Err(invalid(
            "Provide one source per kind, latest and/or historical",
        ));
    }
    inputs
        .into_iter()
        .map(|source| source.into_source(allow_placeholder))
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateArgs {
    code: String,
    name: String,
    description: Option<String>,
    sources: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateArgs {
    provider_id: String,
    name: Option<String>,
    description: Option<String>,
    sources: Option<Vec<Source>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TestArgs {
    source: Source,
    symbol: String,
    currency: Option<String>,
    isin: Option<String>,
    mic: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

fn invalid(error: impl std::fmt::Display) -> AgentToolError {
    AgentToolError::InvalidInput(error.to_string())
}

fn source_schema(allow_placeholder: bool) -> Value {
    let mut schema = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["kind", "format", "url", "pricePath"],
        "properties": {
            "kind": { "enum": ["latest", "historical"] },
            "format": { "enum": ["json", "html", "html_table", "csv"] },
            "url": { "type": "string", "description": "Public HTTPS URL. Templates may appear in the path or query. Omit credentials." },
            "pricePath": { "type": "string", "description": "JSONPath, CSS selector, table:column, or CSV column." },
            "datePath": { "type": "string" },
            "dateFormat": { "type": "string" },
            "dateTimezone": { "type": "string" },
            "currencyPath": { "type": "string" },
            "locale": { "type": "string" }
        }
    });
    if allow_placeholder {
        schema["properties"]["credentialHeader"] = json!({
            "type": "string",
            "description": "Name of the HTTP header that needs a key, e.g. Authorization. Supply only the name. The provider will be disabled until the user sets credentials and enables it in Wealthfolio."
        });
    }
    schema
}

fn provider_result(provider: CustomProviderWithSources) -> Value {
    let needs_credentials = provider
        .sources
        .iter()
        .any(|source| source.headers.is_some());
    json!({
        "providerId": format!("CUSTOM:{}", provider.id),
        "enabled": provider.enabled,
        "needsCredentials": needs_credentials,
    })
}

fn test_result(
    result: TestSourceResult,
    date_format: Option<&str>,
    date_timezone: Option<&str>,
) -> Value {
    // The app preview can successfully discover an HTML table without extracting a quote.
    let price = result.price.filter(|price| price.is_finite());
    let success = result.success && price.is_some();
    json!({
        "success": success,
        "statusCode": result.status_code,
        "price": price,
        "open": result.open,
        "high": result.high,
        "low": result.low,
        "volume": result.volume,
        "currency": result.currency.filter(|currency| {
            currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_alphabetic())
        }),
        "date": result.date.as_deref().and_then(|date| parse_date_in_timezone(date, date_format, date_timezone)),
        "errorCode": result.error_code.or_else(|| (!success).then(|| "CUSTOM_PROVIDER_TEST_FAILED".into())),
    })
}

fn decode<T: serde::de::DeserializeOwned>(args: Value) -> Result<T, AgentToolError> {
    // Serde errors can quote invalid values or keys supplied by the caller.
    serde_json::from_value(args).map_err(|_| {
        invalid("Invalid custom provider arguments. Use the tool schema and omit credentials.")
    })
}

pub(super) enum CustomProviderTool {
    Create,
    Update,
    Test,
}

#[async_trait::async_trait]
impl AgentTool for CustomProviderTool {
    fn name(&self) -> &'static str {
        match self {
            Self::Create => "create_custom_provider",
            Self::Update => "update_custom_provider",
            Self::Test => "test_custom_provider_source",
        }
    }

    fn description(&self) -> &'static str {
        match self {
            Self::Create => "Create a public HTTPS custom price provider. If a source needs an API key, specify its credential header name and Wealthfolio will save the provider disabled for the user to complete in Settings > Market Data. Never ask for the key.",
            Self::Update => "Edit an unauthenticated public custom price provider. Omitted fields are preserved. Supplying sources replaces all its sources. For authenticated providers, use Settings > Market Data.",
            Self::Test => "Run an unauthenticated GET for a public HTTPS quote source and report the extracted quote. Supply the final URL because redirects are disabled. The test never saves a provider or a quote.",
        }
    }

    fn input_schema(&self) -> Value {
        match self {
            Self::Create => json!({
                "type": "object", "additionalProperties": false,
                "required": ["code", "name", "sources"],
                "properties": {
                    "code": { "type": "string" },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "sources": { "type": "array", "minItems": 1, "maxItems": 2, "items": source_schema(true) }
                }
            }),
            Self::Update => json!({
                "type": "object", "additionalProperties": false,
                "required": ["providerId"],
                "properties": {
                    "providerId": { "type": "string", "description": "CUSTOM:<code> from get_market_data_providers." },
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "sources": { "type": "array", "minItems": 1, "maxItems": 2, "items": source_schema(false) }
                }
            }),
            Self::Test => json!({
                "type": "object", "additionalProperties": false,
                "required": ["source", "symbol"],
                "properties": {
                    "source": source_schema(false),
                    "symbol": { "type": "string" },
                    "currency": { "type": "string" },
                    "isin": { "type": "string" },
                    "mic": { "type": "string" },
                    "from": { "type": "string", "format": "date" },
                    "to": { "type": "string", "format": "date" }
                }
            }),
        }
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::MarketDataConfigure]
    }

    fn access_level(&self) -> AgentToolAccess {
        match self {
            Self::Create | Self::Update => AgentToolAccess::Write,
            Self::Test => AgentToolAccess::Read,
        }
    }

    fn is_additive(&self) -> bool {
        matches!(self, Self::Create)
    }

    fn sanitize_args_for_audit(&self, _args: &Value) -> Value {
        json!({})
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let service = env
            .custom_provider_service()
            .ok_or_else(|| invalid("Custom provider setup is unavailable"))?;
        let content = match self {
            Self::Create => {
                let args: CreateArgs = decode(args)?;
                let sources = sources(args.sources, true)?;
                let needs_credentials = sources.iter().any(|source| source.headers.is_some());
                let provider = service.create(NewCustomProvider {
                    code: args.code,
                    name: args.name,
                    description: args.description,
                    priority: None,
                    enabled: Some(!needs_credentials),
                    use_as_fallback: Some(false),
                    sources,
                }).await.map_err(|_| invalid("Could not create the provider. Check that its code is valid and unused, and its source kinds and formats are supported."))?;
                provider_result(provider)
            }
            Self::Update => {
                let args: UpdateArgs = decode(args)?;
                let id = args
                    .provider_id
                    .strip_prefix("CUSTOM:")
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| invalid("Use the provider ID from get_market_data_providers"))?;
                let sources = args
                    .sources
                    .map(|inputs| sources(inputs, false))
                    .transpose()?;
                let provider = service.update(id, UpdateCustomProvider {
                    name: args.name,
                    description: args.description,
                    sources,
                    enabled: None,
                    priority: None,
                    use_as_fallback: None,
                    public_only: true,
                }).await.map_err(|_| invalid("Could not update the provider. Check its ID and that it uses unauthenticated public sources. Manage other sources in Settings > Market Data."))?;
                provider_result(provider)
            }
            Self::Test => {
                let args: TestArgs = decode(args)?;
                let source = args.source.into_source(false)?;
                let date_format = source.date_format.clone();
                let date_timezone = source.date_timezone.clone();
                let latest_csv = source.kind == "latest";
                let result = service.test_public_source(TestSourceRequest {
                    format: source.format,
                    url: source.url,
                    price_path: source.price_path,
                    date_path: source.date_path,
                    date_format: source.date_format,
                    currency_path: source.currency_path,
                    factor: source.factor,
                    invert: source.invert,
                    locale: source.locale,
                    headers: None,
                    method: source.method,
                    body: None,
                    symbol: args.symbol,
                    isin: args.isin,
                    mic: args.mic,
                    currency: args.currency,
                    from: args.from,
                    to: args.to,
                    open_path: source.open_path,
                    high_path: source.high_path,
                    low_path: source.low_path,
                    volume_path: source.volume_path,
                    default_price: source.default_price,
                    date_timezone: source.date_timezone,
                    public_only: true,
                }, latest_csv).await.map_err(|_| invalid("Could not test the feed. Check its URL, public reachability and source mapping."))?;
                test_result(result, date_format.as_deref(), date_timezone.as_deref())
            }
        };
        Ok(AgentToolResult { content })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_is_opt_in_and_audit_omits_source_inputs() {
        let catalog = crate::catalog::AgentToolCatalog::mcp_catalog();
        for tool in [
            CustomProviderTool::Create,
            CustomProviderTool::Update,
            CustomProviderTool::Test,
        ] {
            assert!(catalog.get(tool.name()).is_some());
            assert_eq!(tool.required_scopes(), &[AgentScope::MarketDataConfigure]);
            assert_eq!(
                tool.sanitize_args_for_audit(&json!({"source": {"url": "secret"}})),
                json!({})
            );
        }
    }

    #[test]
    fn test_result_uses_configured_date_format() {
        for (raw_date, format, expected) in [
            ("04-12-2026", "%d-%m-%Y", "2026-12-04"),
            ("01-02-2026", "%m-%d-%Y", "2026-01-02"),
        ] {
            let result = TestSourceResult {
                success: true,
                price: Some(10.0),
                date: Some(raw_date.into()),
                ..Default::default()
            };
            assert_eq!(test_result(result, Some(format), None)["date"], expected);
        }
    }

    #[test]
    fn test_result_reads_epoch_dates_in_the_source_timezone() {
        for (epoch, timezone, expected) in [
            // Midnight on 14 July in Shanghai is 16:00 UTC on 13 July.
            ("1783958400000", Some("Asia/Shanghai"), "2026-07-14"),
            ("1783958400000", None, "2026-07-13"),
            // Exactly midnight UTC is a plain date.
            ("1783987200000", Some("America/New_York"), "2026-07-14"),
        ] {
            let result = TestSourceResult {
                success: true,
                price: Some(10.0),
                date: Some(epoch.into()),
                ..Default::default()
            };
            assert_eq!(test_result(result, None, timezone)["date"], expected);
        }
    }

    #[test]
    fn test_result_requires_an_extracted_price() {
        let preview = TestSourceResult {
            success: true,
            status_code: Some(200),
            ..Default::default()
        };
        let result = test_result(preview, None, None);
        assert_eq!(result["success"], false);
        assert_eq!(result["statusCode"], 200);
        assert_eq!(result["errorCode"], "CUSTOM_PROVIDER_TEST_FAILED");
    }

    #[test]
    fn raw_headers_are_rejected_and_placeholder_is_explicit() {
        let mut args = json!({
            "kind": "latest", "format": "json", "url": "https://example.com/{SYMBOL}",
            "pricePath": "$.price", "credentialHeader": "X-Api-Key"
        });
        assert!(decode::<Source>(args.clone())
            .unwrap()
            .into_source(false)
            .is_err());
        let source = decode::<Source>(args.clone())
            .unwrap()
            .into_source(true)
            .unwrap();
        assert!(source.public_only);
        assert!(source.headers.unwrap().contains("custom-provider-key:"));
        args["headers"] = json!({"Authorization": "hidden"});
        assert!(decode::<Source>(args).is_err());
    }
}
