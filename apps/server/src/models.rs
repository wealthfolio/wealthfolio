use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use wealthfolio_core::accounts as core_accounts;

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    pub is_archived: bool,
    pub tracking_mode: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub platform_id: Option<String>,
    pub account_number: Option<String>,
    pub meta: Option<String>,
    pub provider: Option<String>,
    pub provider_account_id: Option<String>,
}

impl From<core_accounts::Account> for Account {
    fn from(a: core_accounts::Account) -> Self {
        let tracking_mode = match a.tracking_mode {
            core_accounts::TrackingMode::Transactions => "TRANSACTIONS",
            core_accounts::TrackingMode::Holdings => "HOLDINGS",
            core_accounts::TrackingMode::NotSet => "NOT_SET",
        }
        .to_string();
        Self {
            id: a.id,
            name: a.name,
            account_type: a.account_type,
            group: a.group,
            currency: a.currency,
            is_default: a.is_default,
            is_active: a.is_active,
            is_archived: a.is_archived,
            tracking_mode,
            created_at: a.created_at,
            updated_at: a.updated_at,
            platform_id: a.platform_id,
            account_number: a.account_number,
            meta: a.meta,
            provider: a.provider,
            provider_account_id: a.provider_account_id,
        }
    }
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NewAccount {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub account_type: String,
    pub group: Option<String>,
    pub currency: String,
    pub is_default: bool,
    pub is_active: bool,
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default = "default_tracking_mode")]
    pub tracking_mode: String,
    pub platform_id: Option<String>,
    pub account_number: Option<String>,
    pub meta: Option<String>,
    pub provider: Option<String>,
    pub provider_account_id: Option<String>,
}

fn default_tracking_mode() -> String {
    "NOT_SET".to_string()
}

fn parse_tracking_mode(s: &str) -> core_accounts::TrackingMode {
    match s {
        "TRANSACTIONS" => core_accounts::TrackingMode::Transactions,
        "HOLDINGS" => core_accounts::TrackingMode::Holdings,
        _ => core_accounts::TrackingMode::NotSet,
    }
}

impl From<NewAccount> for core_accounts::NewAccount {
    fn from(a: NewAccount) -> Self {
        Self {
            id: a.id,
            name: a.name,
            account_type: a.account_type,
            group: a.group,
            currency: a.currency,
            is_default: a.is_default,
            is_active: a.is_active,
            is_archived: a.is_archived,
            tracking_mode: parse_tracking_mode(&a.tracking_mode),
            platform_id: a.platform_id,
            account_number: a.account_number,
            meta: a.meta,
            provider: a.provider,
            provider_account_id: a.provider_account_id,
        }
    }
}

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AccountUpdate {
    pub id: Option<String>,
    pub name: String,
    pub account_type: String,
    #[serde(
        default,
        deserialize_with = "core_accounts::deserialize_nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub group: Option<Option<String>>,
    pub is_default: bool,
    pub is_active: bool,
    pub is_archived: Option<bool>,
    pub tracking_mode: Option<String>,
    #[serde(
        default,
        deserialize_with = "core_accounts::deserialize_nullable_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub platform_id: Option<Option<String>>,
    pub account_number: Option<String>,
    pub meta: Option<String>,
    pub provider: Option<String>,
    pub provider_account_id: Option<String>,
    #[serde(default)]
    pub clear_pending_review: bool,
}

impl From<AccountUpdate> for core_accounts::AccountUpdate {
    fn from(a: AccountUpdate) -> Self {
        Self {
            id: a.id,
            name: a.name,
            account_type: a.account_type,
            group: a.group,
            is_default: a.is_default,
            is_active: a.is_active,
            is_archived: a.is_archived,
            tracking_mode: a.tracking_mode.map(|s| parse_tracking_mode(&s)),
            platform_id: a.platform_id,
            account_number: a.account_number,
            meta: a.meta,
            provider: a.provider,
            provider_account_id: a.provider_account_id,
            clear_pending_review: a.clear_pending_review,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AccountUpdate;

    #[test]
    fn account_update_group_preserves_presence() {
        let mut body = serde_json::json!({
            "name": "Brokerage", "accountType": "SECURITIES",
            "isDefault": false, "isActive": true
        });
        let read = |value| {
            let update = serde_json::from_value::<AccountUpdate>(value).unwrap();
            wealthfolio_core::accounts::AccountUpdate::from(update).group
        };
        assert_eq!(read(body.clone()), None);
        body["group"] = serde_json::Value::Null;
        assert_eq!(read(body.clone()), Some(None));
        body["group"] = serde_json::json!("Retirement");
        assert_eq!(read(body), Some(Some("Retirement".to_string())));
    }

    #[test]
    fn account_update_platform_preserves_presence() {
        let mut body = serde_json::json!({
            "name": "Checking", "accountType": "CASH",
            "isDefault": false, "isActive": true
        });
        let read = |value| {
            let update = serde_json::from_value::<AccountUpdate>(value).unwrap();
            wealthfolio_core::accounts::AccountUpdate::from(update).platform_id
        };
        assert_eq!(read(body.clone()), None);
        body["platformId"] = serde_json::Value::Null;
        assert_eq!(read(body.clone()), Some(None));
        body["platformId"] = serde_json::json!("bank-a");
        assert_eq!(read(body), Some(Some("bank-a".to_string())));
    }
}
