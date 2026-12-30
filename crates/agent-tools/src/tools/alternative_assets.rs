//! Alternative asset and liability tools.
//!
//! `list_alternative_assets` lists them with their ids and latest values. The
//! two write tools are MCP-only. `prepare_alternative_asset` checks one new
//! property, vehicle, collectible, precious metal, private equity, other asset
//! or liability against the stored ones without writing;
//! `commit_alternative_asset` checks it again and creates it through the core
//! alternative asset service, as the app's quick-add form does. A liability is
//! a manual balance: loans with terms and a payment schedule are set up in the
//! app. With `assetId`, the two edit a stored one's name, notes or link
//! instead. Dated values and balances are saved with the quote import tools.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wealthfolio_core::assets::{
    loan::LoanBalanceSource, ownership_pct_from_metadata, AlternativeAssetServiceTrait,
    AlternativeHolding, Asset, AssetKind, CreateAlternativeAssetRequest, UpdateAssetDetailsRequest,
};
use wealthfolio_core::utils::time_utils::{parse_user_timezone_or_default, user_today};

use crate::constants::MAX_HOLDINGS;
use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// The name length the app's quick-add form accepts.
const NAME_MAX_CHARS: usize = 100;

/// Metadata key of the asset a liability finances.
const LINKED_ASSET_KEY: &str = "linked_asset_id";

/// Liability types the app offers. Credit cards are accounts.
const LIABILITY_TYPES: &[&str] = &[
    "mortgage",
    "auto_loan",
    "student_loan",
    "personal_loan",
    "heloc",
    "other",
];
const METAL_TYPES: &[&str] = &["gold", "silver", "platinum", "palladium"];
const WEIGHT_UNITS: &[&str] = &["oz", "g", "kg"];
const KINDS: &[&str] = &[
    "PROPERTY",
    "VEHICLE",
    "COLLECTIBLE",
    "PRECIOUS_METAL",
    "LIABILITY",
    "OTHER",
];

fn failed(error: impl std::fmt::Display) -> AgentToolError {
    AgentToolError::ExecutionFailed(error.to_string())
}

fn service(
    env: &dyn AgentEnvironment,
) -> Result<Arc<dyn AlternativeAssetServiceTrait>, AgentToolError> {
    env.alternative_asset_service()
        .ok_or_else(|| failed("Alternative assets are not available in this environment"))
}

/// One new alternative asset or liability, as prepare and commit take it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlternativeAssetArgs {
    pub kind: AssetKind,
    pub name: String,
    pub currency: String,
    /// A JSON number or a decimal string.
    pub current_value: Decimal,
    pub value_date: String,
    #[serde(default)]
    pub purchase_price: Option<Decimal>,
    #[serde(default)]
    pub purchase_date: Option<String>,
    /// Liability type, or metal for a precious metal.
    #[serde(default)]
    pub sub_type: Option<String>,
    /// Precious metals: how much is held, in `unit`.
    #[serde(default)]
    pub quantity: Option<Decimal>,
    #[serde(default)]
    pub unit: Option<String>,
    /// Liabilities: the asset the liability finances, such as a property.
    #[serde(default)]
    pub linked_asset_id: Option<String>,
    #[serde(default)]
    pub allow_duplicate_name: bool,
}

/// An edit of a stored alternative asset or liability. Its kind and currency
/// are fixed, and its values are dated quotes, so neither is taken here.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AlternativeAssetEditArgs {
    pub asset_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "super::present")]
    pub notes: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::present")]
    pub linked_asset_id: Option<Option<String>>,
    #[serde(default)]
    pub allow_duplicate_name: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingAlternativeAssetDto {
    pub id: String,
    pub name: Option<String>,
    pub kind: AssetKind,
    pub currency: String,
}

impl From<&Asset> for ExistingAlternativeAssetDto {
    fn from(asset: &Asset) -> Self {
        Self {
            id: asset.id.clone(),
            name: asset.name.clone(),
            kind: asset.kind.clone(),
            currency: asset.quote_ccy.clone(),
        }
    }
}

/// The checked asset: what the preview shows and, when valid, the request
/// the commit sends.
#[derive(Debug)]
struct AlternativeAssetPlan {
    proposed: serde_json::Value,
    name_clash: Vec<ExistingAlternativeAssetDto>,
    warnings: Vec<String>,
    errors: Vec<String>,
    request: Option<CreateAlternativeAssetRequest>,
}

/// One edited field.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlternativeAssetFieldChange {
    pub field: &'static str,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// The checked edit of a stored asset. With no errors and no changes there is
/// nothing to save.
#[derive(Debug)]
struct EditPlan {
    asset: ExistingAlternativeAssetDto,
    changes: Vec<AlternativeAssetFieldChange>,
    name_clash: Vec<ExistingAlternativeAssetDto>,
    errors: Vec<String>,
    request: UpdateAssetDetailsRequest,
}

/// What a call asks for: a new asset, or an edit when it names an `assetId`.
#[derive(Debug)]
enum Plan {
    Create(AlternativeAssetPlan),
    Edit(EditPlan),
}

fn check_name(name: &str, errors: &mut Vec<String>) {
    if name.is_empty() || name.chars().count() > NAME_MAX_CHARS {
        errors.push(format!("name must be 1 to {NAME_MAX_CHARS} characters"));
    }
}

/// The other stored assets of this kind with this name; an error unless a
/// second one is allowed.
fn name_clashes(
    stored: &[Asset],
    kind: &AssetKind,
    name: &str,
    own_id: Option<&str>,
    allowed: bool,
    errors: &mut Vec<String>,
) -> Vec<ExistingAlternativeAssetDto> {
    let wanted = name.to_lowercase();
    let clashes: Vec<ExistingAlternativeAssetDto> = stored
        .iter()
        .filter(|asset| asset.kind == *kind && Some(asset.id.as_str()) != own_id)
        .filter(|asset| {
            asset
                .name
                .as_deref()
                .is_some_and(|stored| stored.trim().to_lowercase() == wanted)
        })
        .map(ExistingAlternativeAssetDto::from)
        .collect();
    if !clashes.is_empty() && !allowed {
        errors.push(format!(
            "Another {} is already named \"{name}\". Set allowDuplicateName only if the user wants a second one.",
            kind.display_name().to_lowercase()
        ));
    }
    clashes
}

/// A liability can finance a stored alternative asset, not another liability.
fn check_link(is_liability: bool, linked: &str, stored: &[Asset], errors: &mut Vec<String>) {
    if !is_liability {
        errors.push("linkedAssetId is for liabilities".to_string());
    } else if !stored.iter().any(|asset| {
        asset.id == linked && asset.kind.is_alternative() && asset.kind != AssetKind::Liability
    }) {
        errors.push(format!(
            "linkedAssetId {linked} is not a stored alternative asset (such as a property)"
        ));
    }
}

/// Text as it is stored: trimmed, and nothing when blank.
fn stored_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Check an edit against the stored asset. Only fields that differ are saved.
fn plan_edit(
    args: &AlternativeAssetEditArgs,
    stored: &[Asset],
) -> Result<EditPlan, AgentToolError> {
    let id = args.asset_id.trim();
    let asset = stored.iter().find(|asset| asset.id == id).ok_or_else(|| {
        AgentToolError::InvalidInput(format!(
            "No alternative asset or liability with id {id}; list_alternative_assets lists them"
        ))
    })?;
    let mut errors = Vec::new();
    let mut changes = Vec::new();
    let mut name_clash = Vec::new();
    let mut request = UpdateAssetDetailsRequest {
        asset_id: asset.id.clone(),
        name: None,
        notes: None,
        metadata: None,
        loan: None,
    };

    if let Some(name) = args.name.as_deref().map(str::trim) {
        if asset.name.as_deref() != Some(name) {
            check_name(name, &mut errors);
            name_clash = name_clashes(
                stored,
                &asset.kind,
                name,
                Some(&asset.id),
                args.allow_duplicate_name,
                &mut errors,
            );
            changes.push(AlternativeAssetFieldChange {
                field: "name",
                from: asset.name.clone(),
                to: Some(name.to_string()),
            });
            request.name = Some(name.to_string());
        }
    }
    if let Some(notes) = &args.notes {
        let (from, to) = (
            stored_text(asset.notes.as_deref()),
            stored_text(notes.as_deref()),
        );
        if from != to {
            request.notes = Some(to.clone().unwrap_or_default());
            changes.push(AlternativeAssetFieldChange {
                field: "notes",
                from,
                to,
            });
        }
    }
    if let Some(linked) = &args.linked_asset_id {
        let from = asset
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get(LINKED_ASSET_KEY))
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let to = stored_text(linked.as_deref());
        if from != to {
            if let Some(linked) = &to {
                let is_liability = asset.kind == AssetKind::Liability;
                check_link(is_liability, linked, stored, &mut errors);
            }
            request.metadata = Some(HashMap::from([(LINKED_ASSET_KEY.to_string(), to.clone())]));
            changes.push(AlternativeAssetFieldChange {
                field: "linkedAssetId",
                from,
                to,
            });
        }
    }
    Ok(EditPlan {
        asset: asset.into(),
        changes,
        name_clash,
        errors,
        request,
    })
}

fn parse_day(field: &str, value: &str, errors: &mut Vec<String>) -> Option<NaiveDate> {
    match NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d") {
        Ok(date) => Some(date),
        Err(_) => {
            errors.push(format!(
                "{field} '{value}' isn't valid; use a date such as 2026-06-30 (YYYY-MM-DD)"
            ));
            None
        }
    }
}

/// Check one new asset against the stored ones.
fn plan_asset(
    args: &AlternativeAssetArgs,
    stored: &[Asset],
    base_currency: &str,
    today: NaiveDate,
) -> AlternativeAssetPlan {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let kind = args.kind.clone();
    let is_liability = kind == AssetKind::Liability;
    if !kind.is_alternative() {
        errors.push(format!("kind must be one of {}", KINDS.join(", ")));
    }

    let name = args.name.trim().to_string();
    check_name(&name, &mut errors);
    let currency = super::currency_code(&args.currency).unwrap_or_else(|| {
        errors.push("currency must be a currency code of letters, such as EUR".to_string());
        String::new()
    });
    if args.current_value < Decimal::ZERO {
        errors.push("currentValue cannot be negative".to_string());
    }
    let value_date = parse_day("valueDate", &args.value_date, &mut errors);
    if value_date.is_some_and(|date| date > today) {
        errors.push(format!(
            "valueDate cannot be in the future; the latest accepted date is {today}"
        ));
    }

    // Purchase details are for assets; a liability's earlier balances are
    // dated balances.
    if is_liability && (args.purchase_price.is_some() || args.purchase_date.is_some()) {
        errors.push(
            "purchaseDate and purchasePrice are for assets; record a liability's earlier balances with the quote import tools".to_string(),
        );
    }
    let purchase_date = args
        .purchase_date
        .as_deref()
        .filter(|_| !is_liability)
        .and_then(|date| parse_day("purchaseDate", date, &mut errors));
    if args
        .purchase_price
        .is_some_and(|price| price < Decimal::ZERO)
    {
        errors.push("purchasePrice cannot be negative".to_string());
    }
    if let (Some(purchase), Some(value)) = (purchase_date, value_date) {
        if purchase >= value {
            errors.push("purchaseDate must be before valueDate".to_string());
        }
    }

    let sub_type = args
        .sub_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);
    let mut metadata = serde_json::Map::new();
    match kind {
        AssetKind::Liability => {
            let sub_type = sub_type.unwrap_or_else(|| "other".to_string());
            if !LIABILITY_TYPES.contains(&sub_type.as_str()) {
                errors.push(format!(
                    "subType for a liability must be one of {}",
                    LIABILITY_TYPES.join(", ")
                ));
            }
            metadata.insert("sub_type".to_string(), json!(sub_type));
        }
        AssetKind::PreciousMetal => {
            match sub_type.as_deref() {
                Some(metal) if METAL_TYPES.contains(&metal) => {
                    metadata.insert("sub_type".to_string(), json!(metal));
                }
                _ => errors.push(format!(
                    "subType for a precious metal must be one of {}",
                    METAL_TYPES.join(", ")
                )),
            }
            match args.quantity {
                Some(quantity) if quantity > Decimal::ZERO => {
                    metadata.insert("quantity".to_string(), json!(quantity.to_string()));
                }
                _ => {
                    errors.push("quantity above zero is required for a precious metal".to_string())
                }
            }
            let unit = args.unit.as_deref().map(str::trim).unwrap_or("oz");
            if WEIGHT_UNITS.contains(&unit) {
                metadata.insert("unit".to_string(), json!(unit));
            } else {
                errors.push(format!("unit must be one of {}", WEIGHT_UNITS.join(", ")));
            }
        }
        _ => {
            if let Some(sub_type) = sub_type {
                metadata.insert("sub_type".to_string(), json!(sub_type));
            }
        }
    }
    if !matches!(kind, AssetKind::PreciousMetal) && (args.quantity.is_some() || args.unit.is_some())
    {
        errors.push("quantity and unit are for precious metals".to_string());
    }

    let linked_asset_id = args
        .linked_asset_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    if let Some(linked) = &linked_asset_id {
        check_link(is_liability, linked, stored, &mut errors);
    }

    let name_clash = name_clashes(
        stored,
        &kind,
        &name,
        None,
        args.allow_duplicate_name,
        &mut errors,
    );

    warnings.push(format!(
        "The currency cannot be changed after the {} is created.",
        if is_liability { "liability" } else { "asset" }
    ));
    if !currency.is_empty() && currency != base_currency && !base_currency.is_empty() {
        warnings.push(format!(
            "Values in {currency} convert to the base currency {base_currency}; the {currency}/{base_currency} exchange rate pair is registered when it is created."
        ));
    }
    if is_liability {
        warnings.push(
            "A liability created here is a manual balance: it has no interest rate, term or payment schedule (set those up in the app). Record its dated balances with prepare_quote_import and commit_quote_import (market-data:write), one row per date; a paid-off balance is 0.".to_string(),
        );
    } else {
        warnings.push(
            "Record further dated values with prepare_quote_import and commit_quote_import (market-data:write).".to_string(),
        );
    }

    let proposed = json!({
        "kind": kind,
        "name": name,
        "currency": currency,
        "currentValue": args.current_value.normalize().to_string(),
        "valueDate": value_date.map(|date| date.to_string()),
        "purchasePrice": args.purchase_price.map(|price| price.normalize().to_string()),
        "purchaseDate": purchase_date.map(|date| date.to_string()),
        "metadata": metadata,
        "linkedAssetId": linked_asset_id,
    });
    let request = match (errors.is_empty(), value_date) {
        (true, Some(value_date)) => Some(CreateAlternativeAssetRequest {
            kind,
            name,
            currency,
            current_value: args.current_value,
            value_date,
            purchase_price: args.purchase_price.filter(|_| !is_liability),
            purchase_date,
            metadata: (!metadata.is_empty()).then_some(serde_json::Value::Object(metadata)),
            linked_asset_id,
            loan: None,
        }),
        _ => None,
    };
    AlternativeAssetPlan {
        proposed,
        name_clash,
        warnings,
        errors,
        request,
    }
}

async fn load_plan(
    env: &dyn AgentEnvironment,
    mut args: serde_json::Value,
) -> Result<Plan, AgentToolError> {
    // A null assetId is one left out.
    if let Some(fields) = args.as_object_mut() {
        if fields.get("assetId").is_some_and(|id| id.is_null()) {
            fields.remove("assetId");
        }
    }
    let stored: Vec<Asset> = env
        .asset_service()
        .get_assets()
        .map_err(failed)?
        .into_iter()
        .filter(|asset| asset.kind.is_alternative())
        .collect();
    if args.get("assetId").is_some() {
        let args: AlternativeAssetEditArgs = serde_json::from_value(args)?;
        return Ok(Plan::Edit(plan_edit(&args, &stored)?));
    }
    let args: AlternativeAssetArgs = serde_json::from_value(args)?;
    let timezone = env
        .settings_service()
        .get_settings()
        .map_err(failed)?
        .timezone;
    let today = user_today(parse_user_timezone_or_default(&timezone));
    Ok(Plan::Create(plan_asset(
        &args,
        &stored,
        &env.base_currency(),
        today,
    )))
}

fn asset_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "assetId": { "type": "string", "description": "Edit this stored alternative asset or liability (id from list_alternative_assets) instead of creating one. Takes only name, notes, linkedAssetId and allowDuplicateName; fields left out stay as they are." },
            "kind": { "type": "string", "enum": KINDS, "description": "Fixed after creation." },
            "name": { "type": "string", "description": "1 to 100 characters." },
            "notes": { "type": ["string", "null"], "description": "Edits only: the asset's notes; null clears them." },
            "currency": { "type": "string", "description": "Currency code, such as EUR. Fixed after creation." },
            "currentValue": { "type": "number", "minimum": 0, "description": "Total value (for a liability, the balance owed) on valueDate, in currency." },
            "valueDate": { "type": "string", "description": "The date of currentValue, such as 2026-06-30 (YYYY-MM-DD). Not a word such as 'today', and not in the future." },
            "purchasePrice": { "type": "number", "minimum": 0, "description": "Assets only: what was paid, for gain." },
            "purchaseDate": { "type": "string", "description": "Assets only: YYYY-MM-DD, before valueDate." },
            "subType": { "type": "string", "description": "Liability: mortgage, auto_loan, student_loan, personal_loan, heloc or other (default). Precious metal: gold, silver, platinum or palladium (required). Other kinds: optional label." },
            "quantity": { "type": "number", "exclusiveMinimum": 0, "description": "Precious metals only: amount held, in unit." },
            "unit": { "type": "string", "enum": WEIGHT_UNITS, "description": "Precious metals only; oz when left out." },
            "linkedAssetId": { "type": ["string", "null"], "description": "Liabilities only: the stored alternative asset it finances, such as a property. In an edit, null removes the link." },
            "allowDuplicateName": { "type": "boolean", "description": "Use the name even though another asset of this kind has it. Set it only when the user wants that." }
        },
        "required": [],
        "description": "To create: kind, name, currency, currentValue and valueDate are required. To edit: assetId and the fields to change."
    })
}

/// Keep the kind, currency, dates and link; never names or amounts.
fn asset_for_audit(args: &serde_json::Value) -> serde_json::Value {
    let mut audit = serde_json::Map::new();
    for key in [
        "assetId",
        "kind",
        "currency",
        "valueDate",
        "purchaseDate",
        "subType",
        "unit",
        "linkedAssetId",
        "allowDuplicateName",
    ] {
        if let Some(value) = args.get(key) {
            audit.insert(key.to_string(), value.clone());
        }
    }
    serde_json::Value::Object(audit)
}

impl Plan {
    fn is_ready(&self) -> bool {
        match self {
            Self::Create(plan) => plan.request.is_some(),
            Self::Edit(plan) => plan.errors.is_empty(),
        }
    }

    fn content(&self) -> serde_json::Value {
        match self {
            Self::Create(plan) => json!({
                "action": "create",
                "proposed": plan.proposed,
                "nameClash": plan.name_clash,
                "warnings": plan.warnings,
                "errors": plan.errors,
            }),
            Self::Edit(plan) => json!({
                "action": "update",
                "asset": plan.asset,
                "changes": plan.changes,
                "nameClash": plan.name_clash,
                "warnings": [],
                "errors": plan.errors,
            }),
        }
    }
}

// ── list_alternative_assets ─────────────────────────────────────────────────

/// One alternative asset or liability with its latest value.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlternativeAssetDto {
    pub id: String,
    pub kind: AssetKind,
    pub name: String,
    pub currency: String,
    /// In `currency`; for a liability, the balance owed. None when no value is
    /// stored, which is not a value of zero.
    pub value: Option<f64>,
    /// The day `value` was recorded for. None for a balance calculated from a
    /// loan's schedule, which is today's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_date: Option<String>,
    /// The user's share (0-100) when one is stored. `value` is the whole
    /// asset; net worth counts only this share of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ownership_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_price: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_asset_id: Option<String>,
    /// Liabilities: a recorded balance, or one calculated from the loan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_source: Option<LoanBalanceSource>,
}

impl From<AlternativeHolding> for AlternativeAssetDto {
    fn from(holding: AlternativeHolding) -> Self {
        let text = |key: &str| {
            holding
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get(key))
                .and_then(|value| value.as_str())
                .map(str::to_string)
        };
        let balance_source = holding.loan.as_ref().and_then(|loan| loan.balance_source);
        let dated = holding.has_value && balance_source != Some(LoanBalanceSource::Schedule);
        Self {
            ownership_pct: ownership_pct_from_metadata(holding.metadata.as_ref())
                .and_then(|pct| pct.to_f64()),
            sub_type: text("sub_type"),
            quantity: text("quantity"),
            unit: text("unit"),
            value: holding
                .has_value
                .then(|| holding.market_value.to_f64())
                .flatten(),
            value_date: dated.then(|| holding.valuation_date.date_naive().to_string()),
            purchase_price: holding.purchase_price.and_then(|price| price.to_f64()),
            purchase_date: holding.purchase_date.map(|date| date.to_string()),
            balance_source,
            linked_asset_id: holding.linked_asset_id,
            id: holding.id,
            kind: holding.kind,
            name: holding.name,
            currency: holding.currency,
        }
    }
}

/// List alternative assets and liabilities with their ids and latest values.
pub struct ListAlternativeAssets;

#[async_trait::async_trait]
impl AgentTool for ListAlternativeAssets {
    fn name(&self) -> &'static str {
        "list_alternative_assets"
    }

    fn description(&self) -> &'static str {
        "List alternative assets (property, vehicles, collectibles, precious metals, other) and liabilities (mortgages and other loans). They belong to no account, so get_holdings does not list them. Returns for each its id, kind, name, currency, latest value (for a liability, the balance owed, as a positive amount; null when none is stored, which is not zero) with the date it was recorded for (valueDate, left out for a balance calculated from a loan's schedule, which is as of today), type, purchase price and date, and for a liability the asset it finances (linkedAssetId) and whether the balance was recorded or calculated from the loan's schedule or original amount (balanceSource). Values are for the whole asset or debt, in each asset's own currency; ownershipPct is the user's share of it when they own or owe only part, and get_net_worth counts only that share. Use get_net_worth for totals in the base currency."
    }

    fn input_schema(&self) -> serde_json::Value {
        json!({ "type": "object", "properties": {}, "required": [] })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::HoldingsRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        _args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let holdings = service(env.as_ref())?
            .get_alternative_holdings()
            .map_err(failed)?;
        let total = holdings.len();
        let assets: Vec<AlternativeAssetDto> = holdings
            .into_iter()
            .take(MAX_HOLDINGS)
            .map(AlternativeAssetDto::from)
            .collect();
        let mut content = json!({ "count": assets.len(), "assets": assets });
        if total > MAX_HOLDINGS {
            content["truncated"] = json!(true);
            content["originalCount"] = json!(total);
        }
        Ok(AgentToolResult { content })
    }
}

// ── prepare / commit ────────────────────────────────────────────────────────

/// Preview creating or editing an alternative asset or liability without
/// saving it.
pub struct PrepareAlternativeAsset;

#[async_trait::async_trait]
impl AgentTool for PrepareAlternativeAsset {
    fn name(&self) -> &'static str {
        "prepare_alternative_asset"
    }

    fn description(&self) -> &'static str {
        "Preview creating an alternative asset (PROPERTY, VEHICLE, COLLECTIBLE, PRECIOUS_METAL, OTHER) or a LIABILITY (mortgage, auto, student or personal loan, HELOC, other), WITHOUT saving. Takes a name, currency, the value or balance owed on a date, and kind details (a liability's type and the asset it finances; a metal's type, quantity and unit; an asset's purchase price and date). A liability created here is a manual balance with no interest rate, term or payment schedule; loans with terms are set up in the app. Returns the asset as it would be created, other assets of that kind with the same name, warnings and errors. A non-base currency registers its exchange rate pair on creation. After commit_alternative_asset, record further dated values or balances with prepare_quote_import / commit_quote_import using the returned assetId. With assetId (from list_alternative_assets), it previews editing that asset instead: its name, its notes, or the asset a liability finances; returns each changed field with its old and new value. Kind and currency cannot be changed, and values are changed with the quote import tools. Show the preview to the user, then pass the same arguments to commit_alternative_asset."
    }

    fn input_schema(&self) -> serde_json::Value {
        asset_schema()
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::HoldingsRead, AgentScope::HoldingsWrite]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Draft
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        asset_for_audit(args)
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let plan = load_plan(env.as_ref(), args).await?;
        let mut content = plan.content();
        content["ready"] = json!(plan.is_ready());
        Ok(AgentToolResult { content })
    }
}

/// Create or edit a reviewed alternative asset or liability.
pub struct CommitAlternativeAsset;

#[async_trait::async_trait]
impl AgentTool for CommitAlternativeAsset {
    fn name(&self) -> &'static str {
        "commit_alternative_asset"
    }

    fn description(&self) -> &'static str {
        "Create one alternative asset or liability, or edit a stored one when assetId is given. This MUTATES data: only call it after prepare_alternative_asset and the user's confirmation, with the same arguments. The asset is checked again; if it has errors (including a name another asset of that kind already has, unless allowDuplicateName is set), nothing is saved and committed is false. An edit changes only the fields the preview listed. Otherwise it creates the asset with its value on valueDate as a manual price, and registers the exchange rate pair of a non-base currency. Returns the assetId to record further dated values or balances with prepare_quote_import / commit_quote_import. Check the result with get_net_worth."
    }

    fn input_schema(&self) -> serde_json::Value {
        asset_schema()
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::HoldingsRead, AgentScope::HoldingsWrite]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        asset_for_audit(args)
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let plan = load_plan(env.as_ref(), args).await?;
        let mut content = plan.content();
        content["committed"] = json!(plan.is_ready());
        let (asset_id, message) = match plan {
            Plan::Create(AlternativeAssetPlan {
                request: Some(request),
                ..
            }) => {
                let created = service(env.as_ref())?
                    .create_alternative_asset(request)
                    .await
                    .map_err(failed)?;
                (
                    created.asset_id,
                    "Created. Record further dated values or balances with prepare_quote_import and commit_quote_import using this assetId, then check get_net_worth.",
                )
            }
            Plan::Edit(plan) if plan.errors.is_empty() => {
                let asset_id = plan.request.asset_id.clone();
                if plan.changes.is_empty() {
                    (asset_id, "Nothing to change.")
                } else {
                    service(env.as_ref())?
                        .update_asset_details(plan.request)
                        .await
                        .map_err(failed)?;
                    (asset_id, "Updated.")
                }
            }
            _ => {
                content["message"] = json!("Nothing was saved; see errors.");
                return Ok(AgentToolResult { content });
            }
        };
        content["assetId"] = json!(asset_id);
        content["message"] = json!(message);
        Ok(AgentToolResult { content })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 8).unwrap()
    }

    fn args(value: serde_json::Value) -> AlternativeAssetArgs {
        serde_json::from_value(value).unwrap()
    }

    fn mortgage() -> serde_json::Value {
        json!({
            "kind": "LIABILITY", "name": "Mortgage", "currency": "eur",
            "currentValue": "250000", "valueDate": "2026-10-31", "subType": "mortgage"
        })
    }

    fn property(id: &str, name: &str) -> Asset {
        Asset {
            id: id.to_string(),
            name: Some(name.to_string()),
            kind: AssetKind::Property,
            quote_ccy: "EUR".to_string(),
            ..Asset::default()
        }
    }

    #[test]
    fn a_liability_is_a_manual_balance_in_its_currency() {
        let mut input = mortgage();
        input["linkedAssetId"] = json!("home");
        let plan = plan_asset(&args(input), &[property("home", "Home")], "USD", today());
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        let request = plan.request.unwrap();
        assert_eq!(request.kind, AssetKind::Liability);
        assert_eq!(request.currency, "EUR");
        assert!(request.loan.is_none());
        assert!(request.purchase_price.is_none());
        assert_eq!(request.linked_asset_id.as_deref(), Some("home"));
        assert_eq!(request.metadata.unwrap()["sub_type"], json!("mortgage"));
        assert!(plan.warnings.iter().any(|w| w.contains("EUR/USD")));
        assert!(plan.warnings.iter().any(|w| w.contains("manual balance")));
    }

    #[test]
    fn liabilities_refuse_asset_fields_and_unknown_links() {
        for (field, value) in [
            ("purchasePrice", json!(1000)),
            ("purchaseDate", json!("2020-01-01")),
            ("linkedAssetId", json!("missing")),
            ("subType", json!("credit_card")),
        ] {
            let mut input = mortgage();
            input[field] = value;
            let plan = plan_asset(&args(input), &[], "USD", today());
            assert!(plan.request.is_none(), "{field}");
        }
        // A liability can't finance another liability.
        let mut loan = property("loan", "Loan");
        loan.kind = AssetKind::Liability;
        let mut input = mortgage();
        input["linkedAssetId"] = json!("loan");
        assert!(plan_asset(&args(input), &[loan], "USD", today())
            .request
            .is_none());
    }

    #[test]
    fn precious_metals_need_a_metal_and_quantity() {
        let gold = json!({
            "kind": "PRECIOUS_METAL", "name": "Gold bars", "currency": "USD",
            "currentValue": 2600, "valueDate": "2026-11-01", "subType": "gold", "quantity": 1
        });
        let plan = plan_asset(&args(gold.clone()), &[], "USD", today());
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        let metadata = plan.request.unwrap().metadata.unwrap();
        assert_eq!(metadata["unit"], json!("oz"));
        assert_eq!(metadata["quantity"], json!("1"));
        for missing in ["subType", "quantity"] {
            let mut input = gold.clone();
            input.as_object_mut().unwrap().remove(missing);
            assert!(plan_asset(&args(input), &[], "USD", today())
                .request
                .is_none());
        }
    }

    #[test]
    fn dates_values_and_kinds_are_checked() {
        for (field, value) in [
            ("valueDate", json!("2026-12-01")),
            ("valueDate", json!("31/10/2026")),
            ("currentValue", json!(-1)),
            ("kind", json!("INVESTMENT")),
            ("name", json!(" ")),
            ("currency", json!("E1R")),
        ] {
            let mut input = mortgage();
            input[field] = value;
            assert!(
                plan_asset(&args(input), &[], "USD", today())
                    .request
                    .is_none(),
                "{field}"
            );
        }
        // A paid-off balance of zero is a valid starting value.
        let mut input = mortgage();
        input["currentValue"] = json!(0);
        assert!(plan_asset(&args(input), &[], "USD", today())
            .request
            .is_some());
        let house = json!({
            "kind": "PROPERTY", "name": "House", "currency": "USD", "currentValue": 500000,
            "valueDate": "2026-01-01", "purchasePrice": 400000, "purchaseDate": "2026-02-01"
        });
        assert!(plan_asset(&args(house), &[], "USD", today())
            .request
            .is_none());
    }

    #[test]
    fn a_name_clash_of_the_same_kind_blocks_unless_allowed() {
        let stored = [property("home", "Home")];
        let house = json!({
            "kind": "PROPERTY", "name": " home ", "currency": "EUR",
            "currentValue": 1, "valueDate": "2026-01-01"
        });
        let plan = plan_asset(&args(house.clone()), &stored, "EUR", today());
        assert_eq!(plan.name_clash.len(), 1);
        assert!(plan.request.is_none());
        let mut allowed = house;
        allowed["allowDuplicateName"] = json!(true);
        assert!(plan_asset(&args(allowed), &stored, "EUR", today())
            .request
            .is_some());
        // Another kind with the same name is no clash.
        let mut liability = mortgage();
        liability["name"] = json!("Home");
        assert!(plan_asset(&args(liability), &stored, "EUR", today())
            .name_clash
            .is_empty());
    }

    #[test]
    fn a_listed_value_is_dated_only_when_it_was_recorded() {
        let holding = |has_value: bool, source: Option<&str>| -> AlternativeAssetDto {
            serde_json::from_value::<AlternativeHolding>(json!({
                "id": "loan", "kind": "LIABILITY", "name": "Loan", "symbol": "Loan",
                "currency": "EUR", "marketValue": "0", "hasValue": has_value,
                "valuationDate": "2024-01-15T12:00:00Z",
                "loan": { "balanceSource": source, "scheduled": source == Some("schedule") }
            }))
            .unwrap()
            .into()
        };
        let paid_off = holding(true, Some("recorded"));
        assert_eq!(paid_off.value, Some(0.0));
        assert_eq!(paid_off.value_date.as_deref(), Some("2024-01-15"));
        let calculated = holding(true, Some("schedule"));
        assert!(calculated.value.is_some() && calculated.value_date.is_none());
        let unknown = holding(false, None);
        assert!(unknown.value.is_none() && unknown.value_date.is_none());
    }

    #[test]
    fn a_listed_asset_keeps_its_whole_value_and_states_the_users_share() {
        let house = |metadata: serde_json::Value| {
            let holding: AlternativeHolding = serde_json::from_value(json!({
                "id": "house", "kind": "PROPERTY", "name": "House", "symbol": "Property",
                "currency": "EUR", "marketValue": "500000", "hasValue": true,
                "valuationDate": "2024-01-15T12:00:00Z", "metadata": metadata
            }))
            .unwrap();
            serde_json::to_value(AlternativeAssetDto::from(holding)).unwrap()
        };
        let shared = house(json!({ "ownership_pct": "50" }));
        assert_eq!(shared["value"], json!(500000.0));
        assert_eq!(shared["ownershipPct"], json!(50.0));
        assert!(house(json!({})).get("ownershipPct").is_none());
    }

    fn edit(value: serde_json::Value, stored: &[Asset]) -> EditPlan {
        plan_edit(&serde_json::from_value(value).unwrap(), stored).unwrap()
    }

    #[test]
    fn an_edit_saves_only_the_fields_that_differ() {
        let mut loan = property("loan", "Loan");
        loan.kind = AssetKind::Liability;
        loan.notes = Some("old".to_string());
        loan.metadata = Some(json!({ "sub_type": "mortgage", "linked_asset_id": "home" }));
        let stored = [property("home", "Home"), property("flat", "Flat"), loan];

        let plan = edit(
            json!({ "assetId": "loan", "name": "Mortgage", "notes": null, "linkedAssetId": "flat" }),
            &stored,
        );
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        let fields: Vec<_> = plan.changes.iter().map(|change| change.field).collect();
        assert_eq!(fields, ["name", "notes", "linkedAssetId"]);
        assert_eq!(plan.request.name.as_deref(), Some("Mortgage"));
        assert_eq!(plan.request.notes.as_deref(), Some(""));
        assert_eq!(
            plan.request.metadata.unwrap()[LINKED_ASSET_KEY].as_deref(),
            Some("flat")
        );

        let unlink = edit(json!({ "assetId": "loan", "linkedAssetId": null }), &stored);
        assert_eq!(unlink.request.metadata.unwrap()[LINKED_ASSET_KEY], None);
        assert!(unlink.request.name.is_none() && unlink.request.notes.is_none());

        let same = edit(
            json!({ "assetId": "loan", "name": "Loan", "notes": "old", "linkedAssetId": "home" }),
            &stored,
        );
        assert!(same.changes.is_empty() && same.errors.is_empty());
    }

    #[test]
    fn an_edit_is_checked_and_cannot_change_kind_currency_or_value() {
        let mut loan = property("loan", "Loan");
        loan.kind = AssetKind::Liability;
        let stored = [property("home", "Home"), property("flat", "Flat"), loan];
        for bad in [
            json!({ "assetId": "flat", "name": " home " }),
            json!({ "assetId": "flat", "name": " " }),
            json!({ "assetId": "flat", "linkedAssetId": "home" }),
            json!({ "assetId": "loan", "linkedAssetId": "loan" }),
        ] {
            assert_eq!(edit(bad.clone(), &stored).errors.len(), 1, "{bad}");
        }
        let missing = serde_json::from_value(json!({ "assetId": "gone" })).unwrap();
        assert!(plan_edit(&missing, &stored).is_err());
        for fixed in ["kind", "currency", "currentValue"] {
            let mut input = json!({ "assetId": "flat" });
            input[fixed] = json!("EUR");
            assert!(serde_json::from_value::<AlternativeAssetEditArgs>(input).is_err());
        }
    }

    #[test]
    fn audit_keeps_no_names_or_amounts() {
        let audit = CommitAlternativeAsset.sanitize_args_for_audit(&json!({
            "kind": "LIABILITY", "name": "Mortgage on 1 Main St", "currency": "EUR",
            "currentValue": 250000, "valueDate": "2026-10-31"
        }));
        assert_eq!(
            audit,
            json!({ "kind": "LIABILITY", "currency": "EUR", "valueDate": "2026-10-31" })
        );
        assert_eq!(
            PrepareAlternativeAsset.input_schema(),
            CommitAlternativeAsset.input_schema()
        );
    }
}
