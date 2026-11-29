//! Entity image service: validates the upload for its role and persists it
//! through `EntityImageRepositoryTrait`, which checks the owner exists.
//!
//! No domain event is emitted; the frontend refreshes its image index on the
//! existing `portfolio:update-complete` signal, as it did for asset logos.

use std::sync::Arc;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use chrono::Utc;

use super::model::{EntityImage, EntityImageKey, EntityImageSummary, SetEntityImage};
use super::traits::{EntityImageRepositoryTrait, EntityImageServiceTrait};
use super::validation::decode_and_validate;
use crate::errors::Result;

pub struct EntityImageService {
    repository: Arc<dyn EntityImageRepositoryTrait>,
}

impl EntityImageService {
    pub fn new(repository: Arc<dyn EntityImageRepositoryTrait>) -> Self {
        Self { repository }
    }
}

#[async_trait]
impl EntityImageServiceTrait for EntityImageService {
    fn get_image(&self, key: &EntityImageKey) -> Result<Option<EntityImage>> {
        self.repository.get(key)
    }

    fn list_images(&self) -> Result<Vec<EntityImageSummary>> {
        self.repository.list_summaries()
    }

    async fn set_image(
        &self,
        key: &EntityImageKey,
        payload: SetEntityImage,
    ) -> Result<EntityImage> {
        key.check_writable()?;
        let validated = decode_and_validate(key.role, &payload.data_base64)?;
        let now = Utc::now().to_rfc3339();
        self.repository
            .upsert(EntityImage {
                id: key.id(),
                entity_type: key.owner.as_str().to_string(),
                entity_id: key.entity_id.clone(),
                role: key.role.as_str().to_string(),
                mime_type: key.role.mime_type().to_string(),
                // Re-encoded so the stored form is canonical (padded, no data: prefix).
                data_base64: BASE64_STANDARD.encode(&validated.bytes),
                sha256: validated.sha256_hex,
                width: validated.width as i32,
                height: validated.height as i32,
                created_at: now.clone(),
                updated_at: now,
            })
            .await
    }

    async fn delete_image(&self, key: &EntityImageKey) -> Result<()> {
        self.repository.delete(key).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::entity_images::{EntityImageOwner, EntityImageRole};
    use crate::errors::{DatabaseError, Error};

    const ONE_PX_PNG_BASE64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    /// Records upserts; owners named `missing` do not exist.
    #[derive(Default)]
    struct FakeRepository {
        written: Mutex<Vec<EntityImage>>,
    }

    #[async_trait]
    impl EntityImageRepositoryTrait for FakeRepository {
        fn get(&self, _key: &EntityImageKey) -> Result<Option<EntityImage>> {
            Ok(None)
        }
        fn list_summaries(&self) -> Result<Vec<EntityImageSummary>> {
            Ok(Vec::new())
        }
        async fn upsert(&self, image: EntityImage) -> Result<EntityImage> {
            if image.entity_id == "missing" {
                return Err(Error::Database(DatabaseError::NotFound(image.id)));
            }
            self.written.lock().unwrap().push(image.clone());
            Ok(image)
        }
        async fn delete(&self, _key: &EntityImageKey) -> Result<bool> {
            Ok(false)
        }
    }

    fn service() -> (EntityImageService, Arc<FakeRepository>) {
        let repository = Arc::new(FakeRepository::default());
        (EntityImageService::new(repository.clone()), repository)
    }

    #[tokio::test]
    async fn set_stores_canonical_row_with_derived_id() {
        let (service, repository) = service();
        let key = EntityImageKey::parse("platform", "QUESTRADE", "logo").unwrap();
        let payload = SetEntityImage {
            data_base64: format!("data:image/png;base64,{ONE_PX_PNG_BASE64}"),
        };
        let stored = service.set_image(&key, payload).await.unwrap();
        assert_eq!(stored.id, "platform:QUESTRADE:logo");
        assert_eq!(stored.entity_type, "platform");
        assert_eq!(stored.role, "logo");
        assert_eq!(stored.mime_type, "image/png");
        assert_eq!(stored.data_base64, ONE_PX_PNG_BASE64);
        assert_eq!(repository.written.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn set_rejects_unsyncable_ids_wrong_format_and_missing_owner() {
        let (service, repository) = service();
        let png = || SetEntityImage {
            data_base64: ONE_PX_PNG_BASE64.to_string(),
        };

        let spaced = EntityImageKey::parse("platform", "MY BROKER", "logo").unwrap();
        assert!(service.set_image(&spaced, png()).await.is_err());

        let cover =
            EntityImageKey::new(EntityImageOwner::Goal, "g-1", EntityImageRole::Cover).unwrap();
        assert!(
            service.set_image(&cover, png()).await.is_err(),
            "PNG is not a cover"
        );

        let missing = EntityImageKey::parse("account", "missing", "logo").unwrap();
        let err = service.set_image(&missing, png()).await.unwrap_err();
        assert!(matches!(err, Error::Database(DatabaseError::NotFound(_))));

        assert!(repository.written.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn asset_logo_wrappers_keep_their_shape() {
        let (service, _repository) = service();
        let logo = service
            .upsert_asset_logo(
                "asset-1",
                crate::assets::UpsertAssetLogo {
                    data_base64: ONE_PX_PNG_BASE64.to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(logo.asset_id, "asset-1");
        assert_eq!(logo.mime_type, "image/png");
    }
}
