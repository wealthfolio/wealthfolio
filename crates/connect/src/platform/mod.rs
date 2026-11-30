//! Platform contracts for Wealthfolio Connect.

use serde::{Deserialize, Serialize};
use wealthfolio_core::errors::{Error, Result, ValidationError};

use crate::broker::PlatformRepositoryTrait;

/// Kind stored on institutions the user creates, beside Connect's `BROKERAGE`.
pub const USER_INSTITUTION_KIND: &str = "INSTITUTION";
const MAX_INSTITUTION_NAME_CHARS: usize = 100;

/// Domain model representing a brokerage platform.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Platform {
    /// Slug identifier (e.g., "QUESTRADE", "INTERACTIVE_BROKERS")
    pub id: String,
    /// Display name of the platform
    pub name: Option<String>,
    /// URL to the platform's website
    pub url: String,
    /// External UUID from broker API
    pub external_id: Option<String>,
    /// Kind of platform (e.g., "BROKERAGE", "BANK")
    pub kind: String,
    /// Website URL for the platform
    pub website_url: Option<String>,
    /// Logo URL for the platform
    pub logo_url: Option<String>,
}

/// Creates an institution of the user's own, or returns the one they already
/// have with that name (ignoring case). It has a UUID id and no broker id, so
/// device sync carries it; Connect platforms stay per device.
pub async fn create_user_platform(
    repository: &dyn PlatformRepositoryTrait,
    name: &str,
) -> Result<Platform> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_INSTITUTION_NAME_CHARS {
        return Err(Error::Validation(ValidationError::InvalidInput(format!(
            "An institution name must have 1 to {MAX_INSTITUTION_NAME_CHARS} characters"
        ))));
    }
    let existing = repository.list()?.into_iter().find(|platform| {
        platform.kind == USER_INSTITUTION_KIND
            && platform
                .name
                .as_deref()
                .is_some_and(|stored| stored.trim().to_lowercase() == name.to_lowercase())
    });
    if let Some(platform) = existing {
        return Ok(platform);
    }
    repository
        .upsert(Platform {
            id: uuid::Uuid::new_v4().to_string(),
            name: Some(name.to_string()),
            url: String::new(),
            external_id: None,
            kind: USER_INSTITUTION_KIND.to_string(),
            website_url: None,
            logo_url: None,
        })
        .await
}
