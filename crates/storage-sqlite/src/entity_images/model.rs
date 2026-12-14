//! Database model for entity images.
//!
//! Field names equal column names with no serde renames: the row is serialized
//! verbatim into the sync outbox payload and the generic sync apply path
//! rejects keys that are not table columns.

use diesel::prelude::*;
use serde::{Deserialize, Serialize};

use wealthfolio_core::entity_images::EntityImage;

#[derive(
    Queryable,
    Identifiable,
    Insertable,
    AsChangeset,
    Selectable,
    Serialize,
    Deserialize,
    PartialEq,
    Debug,
    Clone,
)]
#[diesel(table_name = crate::schema::entity_images)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct EntityImageDB {
    pub id: String,
    pub entity_type: String,
    pub entity_id: String,
    pub role: String,
    pub mime_type: String,
    pub data: String,
    pub sha256: String,
    pub width: i32,
    pub height: i32,
    pub created_at: String,
    pub updated_at: String,
}

impl From<EntityImageDB> for EntityImage {
    fn from(db: EntityImageDB) -> Self {
        Self {
            id: db.id,
            entity_type: db.entity_type,
            entity_id: db.entity_id,
            role: db.role,
            mime_type: db.mime_type,
            data_base64: db.data,
            sha256: db.sha256,
            width: db.width,
            height: db.height,
            created_at: db.created_at,
            updated_at: db.updated_at,
        }
    }
}

impl From<EntityImage> for EntityImageDB {
    fn from(image: EntityImage) -> Self {
        Self {
            id: image.id,
            entity_type: image.entity_type,
            entity_id: image.entity_id,
            role: image.role,
            mime_type: image.mime_type,
            data: image.data_base64,
            sha256: image.sha256,
            width: image.width,
            height: image.height,
            created_at: image.created_at,
            updated_at: image.updated_at,
        }
    }
}
