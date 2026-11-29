//! Wire shapes of the `/assets/logos` routes and asset logo commands. The
//! logos themselves are entity images (`asset`, asset id, `logo`).

use serde::{Deserialize, Serialize};

use crate::entity_images::{EntityImage, EntityImageOwner, EntityImageSummary};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetLogo {
    pub asset_id: String,
    pub mime_type: String,
    pub data_base64: String,
    pub sha256: String,
    pub width: i32,
    pub height: i32,
    pub created_at: String,
    pub updated_at: String,
}

/// Lightweight index entry (no bytes) for the frontend logo registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetLogoSummary {
    pub asset_id: String,
    pub display_code: Option<String>,
    pub sha256: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertAssetLogo {
    pub data_base64: String,
}

impl From<EntityImage> for AssetLogo {
    fn from(image: EntityImage) -> Self {
        Self {
            asset_id: image.entity_id,
            mime_type: image.mime_type,
            data_base64: image.data_base64,
            sha256: image.sha256,
            width: image.width,
            height: image.height,
            created_at: image.created_at,
            updated_at: image.updated_at,
        }
    }
}

impl AssetLogoSummary {
    /// The asset logo entries of an image index.
    pub fn from_index(summaries: Vec<EntityImageSummary>) -> Vec<Self> {
        summaries
            .into_iter()
            .filter(|summary| summary.entity_type == EntityImageOwner::Asset)
            .map(|summary| Self {
                asset_id: summary.entity_id,
                display_code: summary.display_code,
                sha256: summary.sha256,
                updated_at: summary.updated_at,
            })
            .collect()
    }
}
