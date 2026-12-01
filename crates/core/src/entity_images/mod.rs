//! Uploaded images owned by app records (asset, platform, account and
//! payee logos, goal covers).

mod model;
mod service;
mod traits;
mod validation;

pub use model::{
    entity_image_id, EntityImage, EntityImageKey, EntityImageOwner, EntityImageRole,
    EntityImageSummary, SetEntityImage, MAX_COVER_HEIGHT, MAX_COVER_WIDTH, MAX_ENTITY_IMAGE_BYTES,
    MAX_LOGO_DIMENSION, MIME_JPEG, MIME_PNG,
};
pub use service::EntityImageService;
pub use traits::{EntityImageRepositoryTrait, EntityImageServiceTrait};
pub use validation::{decode_and_validate, ValidatedImage};
