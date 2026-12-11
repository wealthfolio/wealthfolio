//! Entity image repository and service traits.

use async_trait::async_trait;

use super::model::{EntityImage, EntityImageKey, EntityImageSummary, SetEntityImage};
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
}
