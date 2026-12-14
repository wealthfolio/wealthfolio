//! Opens the desktop app's profile registry (`profiles.json` and each
//! profile's database) in place, and picks the profile to open as desktop
//! startup does: the only profile opens by itself unless it is locked;
//! otherwise the app names the profile, with its password when it has one.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use uuid::Uuid;
use wealthfolio_core::profiles::{ProfileError, ProfilePaths, ProfileRegistry, ProfileSummary};
use wealthfolio_core::secrets::SecretStore;

use crate::api::WealthfolioCore;
use crate::error::{BridgeError, BridgeResult};

/// Returned when several profiles exist and none was named.
pub(crate) const PROFILE_CHOICE_REQUIRED: &str = "PROFILE_CHOICE_REQUIRED";

/// A profile the app can offer to open. Carries no financial data.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub avatar_id: String,
    pub lock_enabled: bool,
}

impl From<ProfileSummary> for ProfileInfo {
    fn from(summary: ProfileSummary) -> Self {
        Self {
            id: summary.id.to_string(),
            name: summary.name,
            avatar_id: summary.avatar_id,
            lock_enabled: summary.lock_enabled,
        }
    }
}

/// The open profile and the registry it came from.
pub(crate) struct OpenProfile {
    pub id: Uuid,
    /// Holds the installation lock for as long as the core is open; `None`
    /// once it was released, so another profile can open.
    registry: Mutex<Option<Arc<ProfileRegistry>>>,
}

impl OpenProfile {
    pub(crate) fn new(id: Uuid, registry: Arc<ProfileRegistry>) -> Self {
        Self {
            id,
            registry: Mutex::new(Some(registry)),
        }
    }

    fn registry(&self) -> BridgeResult<Arc<ProfileRegistry>> {
        self.registry
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .ok_or(BridgeError::Cancelled)
    }

    pub(crate) fn release(&self) {
        drop(self.registry.lock().ok().and_then(|mut slot| slot.take()));
    }
}

#[uniffi::export]
impl WealthfolioCore {
    /// The profile this core opened.
    pub fn profile(&self) -> BridgeResult<ProfileInfo> {
        let registry = self.profile.registry()?;
        let profile = registry.profile(self.profile.id)?;
        Ok(ProfileSummary::from(&profile).into())
    }

    /// How many profiles the data folder holds.
    pub fn profile_count(&self) -> BridgeResult<u32> {
        let count = self.profile.registry()?.list()?.len();
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Renames the open profile and changes its avatar.
    pub fn update_profile(&self, name: String, avatar_id: String) -> BridgeResult<ProfileInfo> {
        self.profile
            .registry()?
            .update(self.profile.id, &name, &avatar_id)?;
        self.profile()
    }

    /// Adds a profile without a password; it opens once this one is closed.
    pub fn create_profile(&self, name: String, avatar_id: String) -> BridgeResult<ProfileInfo> {
        Ok(self.profile.registry()?.create(&name, &avatar_id)?.into())
    }
}

/// An unlocked profile. The registry stays open for the session: it holds the
/// installation lock, so the desktop app cannot open the same data meanwhile.
pub(crate) struct OpenedProfile {
    pub id: Uuid,
    pub registry: Arc<ProfileRegistry>,
    pub paths: ProfilePaths,
    pub secret_store: Arc<dyn SecretStore>,
}

/// Opens the registry under `data_dir`, as the desktop app lays it out: the
/// pre-profile database at `<data_dir>/app.db` becomes the default profile.
///
/// `profiles.json` stores that database as an absolute path. With
/// `folder_database` (a copied folder) the default profile opens
/// `<data_dir>/app.db` instead, so a copy never reaches the original's file.
fn open_registry(
    data_dir: &str,
    secrets: Arc<dyn SecretStore>,
    folder_database: bool,
) -> BridgeResult<ProfileRegistry> {
    let root = PathBuf::from(data_dir);
    let legacy = root.join("app.db");
    let registry = ProfileRegistry::open(root, legacy.clone(), secrets)?;
    // Mobile sandboxes can move while preserving profiles.json.
    if folder_database || cfg!(target_os = "ios") {
        return Ok(registry.with_legacy_database_path(legacy));
    }
    Ok(registry)
}

pub(crate) fn list(
    data_dir: &str,
    secrets: Arc<dyn SecretStore>,
) -> BridgeResult<Vec<ProfileInfo>> {
    Ok(open_registry(data_dir, secrets, false)?
        .list()?
        .into_iter()
        .map(ProfileInfo::from)
        .collect())
}

pub(crate) fn open(
    data_dir: &str,
    secrets: Arc<dyn SecretStore>,
    profile_id: Option<&str>,
    password: Option<&str>,
    folder_database: bool,
) -> BridgeResult<OpenedProfile> {
    let registry = open_registry(data_dir, secrets, folder_database)?;
    let id = match profile_id {
        Some(id) => Uuid::parse_str(id).map_err(|_| ProfileError::NotFound)?,
        None => match registry.list()?.as_slice() {
            [only] => only.id,
            _ => {
                return Err(BridgeError::Profile {
                    code: PROFILE_CHOICE_REQUIRED.to_string(),
                    message: "Choose a profile to open.".to_string(),
                })
            }
        },
    };
    registry.verify(id, password)?;
    let profile = registry.profile(id)?;
    Ok(OpenedProfile {
        id,
        paths: registry.paths(&profile),
        secret_store: registry.secret_store(&profile),
        registry: Arc::new(registry),
    })
}
