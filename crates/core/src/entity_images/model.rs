//! Uploaded images that belong to a record in the app: asset, platform,
//! account and payee logos, goal covers.
//!
//! One row per (owner type, owner id, role). The row id is
//! `type:owner_id:role`, so two devices uploading for the same owner and role
//! write the same row and the later upload wins. Bytes are stored as base64
//! text so a row rides device sync (no blob channel) and DB-only backups.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::errors::{Error, Result, ValidationError};
use crate::sync::{is_sync_entity_id, MAX_SYNC_ENTITY_ID_LEN};

/// Maximum decoded size of any image (fits the relay's per-event cap).
pub const MAX_ENTITY_IMAGE_BYTES: usize = 150 * 1024;
/// Maximum width and height of a logo.
pub const MAX_LOGO_DIMENSION: u32 = 256;
/// Maximum width of a cover.
pub const MAX_COVER_WIDTH: u32 = 1400;
/// Maximum height of a cover.
pub const MAX_COVER_HEIGHT: u32 = 580;
pub const MIME_PNG: &str = "image/png";
pub const MIME_JPEG: &str = "image/jpeg";

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(ValidationError::InvalidInput(message.into()))
}

/// The kind of record an image belongs to. The stored column is free text with
/// no CHECK, so a newer app can add a type; this app ignores rows whose type it
/// does not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityImageOwner {
    Asset,
    Platform,
    Account,
    Goal,
    Payee,
}

impl EntityImageOwner {
    pub const ALL: [EntityImageOwner; 5] = [
        Self::Asset,
        Self::Platform,
        Self::Account,
        Self::Goal,
        Self::Payee,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Platform => "platform",
            Self::Account => "account",
            Self::Goal => "goal",
            Self::Payee => "payee",
        }
    }

    /// The one role each owner type takes today.
    pub fn role(self) -> EntityImageRole {
        match self {
            Self::Asset | Self::Platform | Self::Account | Self::Payee => EntityImageRole::Logo,
            Self::Goal => EntityImageRole::Cover,
        }
    }

    pub fn allows_role(self, role: EntityImageRole) -> bool {
        self.role() == role
    }
}

impl fmt::Display for EntityImageOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EntityImageOwner {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|owner| owner.as_str() == value)
            .ok_or_else(|| invalid(format!("Unsupported image owner type '{value}'")))
    }
}

/// What the image is used for: `logo` is a square PNG, `cover` a wide JPEG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityImageRole {
    Logo,
    Cover,
}

impl EntityImageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Logo => "logo",
            Self::Cover => "cover",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Logo => MIME_PNG,
            Self::Cover => MIME_JPEG,
        }
    }
}

impl fmt::Display for EntityImageRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EntityImageRole {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "logo" => Ok(Self::Logo),
            "cover" => Ok(Self::Cover),
            other => Err(invalid(format!("Unsupported image role '{other}'"))),
        }
    }
}

/// Identifies one image slot: an owner record and a role.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntityImageKey {
    pub owner: EntityImageOwner,
    pub entity_id: String,
    pub role: EntityImageRole,
}

impl EntityImageKey {
    /// Parses a key from command input: a known type, a known role, the role
    /// that type takes, and a non-empty owner id.
    pub fn parse(owner: &str, entity_id: &str, role: &str) -> Result<Self> {
        Self::new(
            EntityImageOwner::from_str(owner)?,
            entity_id,
            EntityImageRole::from_str(role)?,
        )
    }

    pub fn new(owner: EntityImageOwner, entity_id: &str, role: EntityImageRole) -> Result<Self> {
        if !owner.allows_role(role) {
            return Err(invalid(format!(
                "A {owner} image cannot have the role '{role}'"
            )));
        }
        if entity_id.is_empty() {
            return Err(invalid("An image needs an owner id"));
        }
        Ok(Self {
            owner,
            entity_id: entity_id.to_string(),
            role,
        })
    }

    /// Checked before a write: the id must be one sync can carry, letters,
    /// digits and `_ . : -`, at most 256 characters in all. A colon in the
    /// owner id is unambiguous, because neither the type nor the role
    /// contains one. Reads and deletes take any id, so a row moved from
    /// older data can still be shown and removed.
    pub fn check_writable(&self) -> Result<()> {
        if is_sync_entity_id(&self.id()) {
            return Ok(());
        }
        Err(invalid(format!(
            "This {} cannot have an image: with its prefix its id must be at most {} characters of letters, digits and _ . : -",
            self.owner, MAX_SYNC_ENTITY_ID_LEN
        )))
    }

    /// `type:owner_id:role`. Migrations build the same string in SQL.
    pub fn id(&self) -> String {
        entity_image_id(self.owner.as_str(), &self.entity_id, self.role.as_str())
    }
}

pub fn entity_image_id(owner: &str, entity_id: &str, role: &str) -> String {
    format!("{owner}:{entity_id}:{role}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityImage {
    pub id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub role: String,
    pub mime_type: String,
    pub data_base64: String,
    pub sha256: String,
    pub width: i32,
    pub height: i32,
    pub created_at: String,
    pub updated_at: String,
}

/// Index entry without bytes, for the frontend image registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityImageSummary {
    pub entity_type: EntityImageOwner,
    pub entity_id: String,
    pub role: EntityImageRole,
    /// The asset's display code, for the registry's symbol index; assets only.
    pub display_code: Option<String>,
    pub sha256: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetEntityImage {
    pub data_base64: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_joins_type_owner_and_role() {
        let key = EntityImageKey::parse("account", "7f3a9c12-4b6e-4d1a-9e55-0c2f8a61b3d4", "logo")
            .unwrap();
        assert_eq!(
            key.id(),
            "account:7f3a9c12-4b6e-4d1a-9e55-0c2f8a61b3d4:logo"
        );
        assert_eq!(
            EntityImageKey::parse("platform", "INTERACTIVE_BROKERS", "logo")
                .unwrap()
                .id(),
            "platform:INTERACTIVE_BROKERS:logo"
        );
        assert_eq!(
            EntityImageKey::parse("goal", "g-1", "cover").unwrap().id(),
            "goal:g-1:cover"
        );
        assert_eq!(
            EntityImageKey::parse("payee", "p-1", "logo").unwrap().id(),
            "payee:p-1:logo"
        );
    }

    #[test]
    fn unknown_type_or_role_and_wrong_role_are_rejected() {
        assert!(EntityImageKey::parse("event", "e-1", "logo").is_err());
        assert!(EntityImageKey::parse("asset", "a-1", "banner").is_err());
        assert!(EntityImageKey::parse("goal", "g-1", "logo").is_err());
        assert!(EntityImageKey::parse("account", "a-1", "cover").is_err());
        assert!(EntityImageKey::parse("payee", "p-1", "cover").is_err());
    }

    #[test]
    fn owner_id_must_fit_the_sync_id_rule_to_be_written() {
        // A colon is unambiguous: type and role never contain one.
        let legacy = EntityImageKey::parse("asset", "SEC:AAPL:XNAS", "logo").unwrap();
        assert_eq!(legacy.id(), "asset:SEC:AAPL:XNAS:logo");
        legacy.check_writable().unwrap();

        assert!(EntityImageKey::parse("asset", "", "logo").is_err());
        for bad in ["has space", "slash/id", "emoji😀"] {
            // Parsed, so a moved row can still be read and deleted, but not written.
            let key = EntityImageKey::parse("asset", bad, "logo").unwrap();
            assert!(key.check_writable().is_err(), "{bad:?}");
        }

        // "platform:" + id + ":logo" adds 14 characters.
        let longest = "p".repeat(MAX_SYNC_ENTITY_ID_LEN - 14);
        let key = EntityImageKey::parse("platform", &longest, "logo").unwrap();
        assert_eq!(key.id().len(), MAX_SYNC_ENTITY_ID_LEN);
        key.check_writable().unwrap();
        let too_long = "p".repeat(MAX_SYNC_ENTITY_ID_LEN - 13);
        let key = EntityImageKey::parse("platform", &too_long, "logo").unwrap();
        assert!(key.check_writable().is_err());
    }
}
