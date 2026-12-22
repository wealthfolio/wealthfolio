//! Platform contracts for Wealthfolio Connect.

use serde::{Deserialize, Serialize};
use wealthfolio_core::errors::{DatabaseError, Error, Result, ValidationError};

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

/// The platforms a build lists: without Connect, only the institutions the
/// user created.
pub fn visible_platforms(platforms: Vec<Platform>, connect_enabled: bool) -> Vec<Platform> {
    platforms
        .into_iter()
        .filter(|platform| connect_enabled || platform.kind == USER_INSTITUTION_KIND)
        .collect()
}

/// Creates an institution of the user's own, or returns the one they already
/// have with that name (ignoring case). It has a UUID id and no broker id, so
/// device sync carries it; Connect platforms stay per device.
pub async fn create_user_platform(
    repository: &dyn PlatformRepositoryTrait,
    name: &str,
) -> Result<Platform> {
    let name = valid_institution_name(name)?;
    if let Some(platform) = find_user_platform_by_name(repository, name)? {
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

/// Renames an institution the user created, for every account linked to it. A
/// name another of their institutions has is refused: two with one name could
/// not be told apart.
pub async fn rename_user_platform(
    repository: &dyn PlatformRepositoryTrait,
    platform_id: &str,
    name: &str,
) -> Result<Platform> {
    let name = valid_institution_name(name)?;
    let platform = user_platform(repository, platform_id)?;
    if find_user_platform_by_name(repository, name)?.is_some_and(|other| other.id != platform.id) {
        return Err(Error::Validation(ValidationError::InvalidInput(format!(
            "An institution named '{name}' already exists"
        ))));
    }
    repository
        .upsert(Platform {
            name: Some(name.to_string()),
            ..platform
        })
        .await
}

/// Deletes an institution the user created, with its logo. Its accounts stay,
/// without an institution (`ON DELETE SET NULL`).
pub async fn delete_user_platform(
    repository: &dyn PlatformRepositoryTrait,
    platform_id: &str,
) -> Result<()> {
    let platform = user_platform(repository, platform_id)?;
    repository.delete(&platform.id).await?;
    Ok(())
}

fn valid_institution_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_INSTITUTION_NAME_CHARS {
        return Err(Error::Validation(ValidationError::InvalidInput(format!(
            "An institution name must have 1 to {MAX_INSTITUTION_NAME_CHARS} characters"
        ))));
    }
    Ok(name)
}

/// The user's institution with this name, ignoring case.
fn find_user_platform_by_name(
    repository: &dyn PlatformRepositoryTrait,
    name: &str,
) -> Result<Option<Platform>> {
    Ok(repository.list()?.into_iter().find(|platform| {
        platform.kind == USER_INSTITUTION_KIND
            && platform
                .name
                .as_deref()
                .is_some_and(|stored| stored.trim().to_lowercase() == name.to_lowercase())
    }))
}

/// An institution the user may change. Connect's are refused: broker sync owns
/// them and would write them back.
fn user_platform(repository: &dyn PlatformRepositoryTrait, platform_id: &str) -> Result<Platform> {
    let platform = repository.get_by_id(platform_id)?.ok_or_else(|| {
        Error::Database(DatabaseError::NotFound(format!(
            "Institution {platform_id} not found"
        )))
    })?;
    if platform.kind != USER_INSTITUTION_KIND {
        return Err(Error::Validation(ValidationError::InvalidInput(
            "An institution set by a connected broker can't be changed".to_string(),
        )));
    }
    Ok(platform)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_connect_only_user_institutions_are_visible() {
        let platforms = || {
            [("QUESTRADE", "BROKERAGE"), ("bank", USER_INSTITUTION_KIND)]
                .map(|(id, kind)| Platform {
                    id: id.to_string(),
                    kind: kind.to_string(),
                    ..Default::default()
                })
                .to_vec()
        };
        let ids = |connect_enabled| {
            visible_platforms(platforms(), connect_enabled)
                .into_iter()
                .map(|platform| platform.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true), ["QUESTRADE", "bank"]);
        assert_eq!(ids(false), ["bank"]);
    }
}
