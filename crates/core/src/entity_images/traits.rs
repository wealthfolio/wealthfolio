//! Entity image repository and service traits.

use async_trait::async_trait;

use super::model::{
    EntityImage, EntityImageKey, EntityImageOwner, EntityImageRole, EntityImageSummary,
    SetEntityImage,
};
use crate::assets::{AssetLogo, AssetLogoSummary, UpsertAssetLogo};
use crate::errors::Result;

#[async_trait]
pub trait EntityImageRepositoryTrait: Send + Sync {
    /// The image in this slot, `Ok(None)` when there is none or its owner
    /// record does not exist.
    fn get(&self, key: &EntityImageKey) -> Result<Option<EntityImage>>;

    /// Every image of a known type whose owner exists, without bytes.
    fn list_summaries(&self) -> Result<Vec<EntityImageSummary>>;

    /// Inserts or replaces the image in its slot. Fails with `NotFound`,
    /// checked inside the write, when the owner record does not exist.
    async fn upsert(&self, image: EntityImage) -> Result<EntityImage>;

    /// Deletes the image; returns `true` when a row was removed.
    async fn delete(&self, key: &EntityImageKey) -> Result<bool>;
}

#[async_trait]
pub trait EntityImageServiceTrait: Send + Sync {
    fn get_image(&self, key: &EntityImageKey) -> Result<Option<EntityImage>>;

    fn list_images(&self) -> Result<Vec<EntityImageSummary>>;

    async fn set_image(&self, key: &EntityImageKey, payload: SetEntityImage)
        -> Result<EntityImage>;

    async fn delete_image(&self, key: &EntityImageKey) -> Result<()>;

    // The asset logo commands and routes keep their names and shapes.

    fn get_asset_logo(&self, asset_id: &str) -> Result<Option<AssetLogo>> {
        Ok(self
            .get_image(&asset_logo_key(asset_id)?)?
            .map(AssetLogo::from))
    }

    fn list_asset_logos(&self) -> Result<Vec<AssetLogoSummary>> {
        Ok(AssetLogoSummary::from_index(self.list_images()?))
    }

    async fn upsert_asset_logo(
        &self,
        asset_id: &str,
        payload: UpsertAssetLogo,
    ) -> Result<AssetLogo> {
        let payload = SetEntityImage {
            data_base64: payload.data_base64,
        };
        Ok(self
            .set_image(&asset_logo_key(asset_id)?, payload)
            .await?
            .into())
    }

    async fn delete_asset_logo(&self, asset_id: &str) -> Result<()> {
        self.delete_image(&asset_logo_key(asset_id)?).await
    }
}

fn asset_logo_key(asset_id: &str) -> Result<EntityImageKey> {
    EntityImageKey::new(EntityImageOwner::Asset, asset_id, EntityImageRole::Logo)
}
