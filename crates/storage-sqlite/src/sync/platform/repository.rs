//! Repository for managing platform/brokerage data in the local database.

use async_trait::async_trait;
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use std::sync::Arc;

use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::platforms;
use crate::schema::platforms::dsl::*;
use wealthfolio_connect::broker::PlatformRepositoryTrait;
use wealthfolio_connect::Platform as ConnectPlatform;
use wealthfolio_core::errors::Result;

use super::model::{Platform, PlatformDB};

/// Repository for platform CRUD operations
pub struct PlatformRepository {
    pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl PlatformRepository {
    pub fn new(
        pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        writer: WriteHandle,
    ) -> Self {
        Self { pool, writer }
    }

    /// Get a platform by its slug ID
    pub fn get_by_id(&self, platform_id: &str) -> Result<Option<Platform>> {
        let mut conn = get_connection(&self.pool)?;

        let result = platforms
            .select(PlatformDB::as_select())
            .find(platform_id)
            .first::<PlatformDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(result.map(Platform::from))
    }

    /// Get a platform by its external UUID
    pub fn get_by_external_id(&self, ext_id: &str) -> Result<Option<Platform>> {
        let mut conn = get_connection(&self.pool)?;

        let result = platforms
            .select(PlatformDB::as_select())
            .filter(external_id.eq(ext_id))
            .first::<PlatformDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(result.map(Platform::from))
    }

    /// List all platforms
    pub fn list(&self) -> Result<Vec<Platform>> {
        let mut conn = get_connection(&self.pool)?;

        let results = platforms
            .select(PlatformDB::as_select())
            .order(name.asc())
            .load::<PlatformDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(results.into_iter().map(Platform::from).collect())
    }

    /// Upsert a platform (insert or update on conflict)
    pub async fn upsert(&self, platform: Platform) -> Result<Platform> {
        let platform_db: PlatformDB = platform.into();

        self.writer
            .exec_tx(move |tx| {
                let existed = platforms::table
                    .find(&platform_db.id)
                    .select(platforms::id)
                    .first::<String>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?
                    .is_some();

                // Try to insert, on conflict update
                diesel::insert_into(platforms::table)
                    .values(&platform_db)
                    .on_conflict(platforms::id)
                    .do_update()
                    .set((
                        platforms::name.eq(&platform_db.name),
                        platforms::url.eq(&platform_db.url),
                        platforms::external_id.eq(&platform_db.external_id),
                    ))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                if existed {
                    tx.update(&platform_db)?;
                } else {
                    tx.insert(&platform_db)?;
                }

                // Return the platform
                Ok(Platform::from(platform_db))
            })
            .await
    }

    /// Delete a platform by ID
    pub async fn delete(&self, platform_id: &str) -> Result<usize> {
        let id_to_delete = platform_id.to_string();
        self.writer
            .exec_tx(move |tx| {
                let existing_platform = platforms
                    .select(PlatformDB::as_select())
                    .find(&id_to_delete)
                    .first::<PlatformDB>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;
                let affected = diesel::delete(platforms.find(&id_to_delete))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                if affected > 0 {
                    if let Some(existing) = existing_platform.as_ref() {
                        tx.delete_model(existing);
                    }
                }
                Ok(affected)
            })
            .await
    }
}

impl From<Platform> for ConnectPlatform {
    fn from(value: Platform) -> Self {
        Self {
            id: value.id,
            name: value.name,
            url: value.url,
            external_id: value.external_id,
            kind: value.kind,
            website_url: value.website_url,
            logo_url: value.logo_url,
        }
    }
}

impl From<ConnectPlatform> for Platform {
    fn from(value: ConnectPlatform) -> Self {
        Self {
            id: value.id,
            name: value.name,
            url: value.url,
            external_id: value.external_id,
            kind: value.kind,
            website_url: value.website_url,
            logo_url: value.logo_url,
        }
    }
}

#[async_trait]
impl PlatformRepositoryTrait for PlatformRepository {
    fn get_by_id(&self, platform_id: &str) -> Result<Option<ConnectPlatform>> {
        PlatformRepository::get_by_id(self, platform_id).map(|p| p.map(Into::into))
    }

    fn get_by_external_id(&self, ext_id: &str) -> Result<Option<ConnectPlatform>> {
        PlatformRepository::get_by_external_id(self, ext_id).map(|p| p.map(Into::into))
    }

    fn list(&self) -> Result<Vec<ConnectPlatform>> {
        PlatformRepository::list(self).map(|items| items.into_iter().map(Into::into).collect())
    }

    async fn upsert(&self, platform: ConnectPlatform) -> Result<ConnectPlatform> {
        PlatformRepository::upsert(self, platform.into())
            .await
            .map(Into::into)
    }

    async fn delete(&self, platform_id: &str) -> Result<usize> {
        PlatformRepository::delete(self, platform_id).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use diesel::connection::SimpleConnection;
    use diesel::prelude::*;

    use super::{Platform, PlatformRepository};
    use crate::db::{
        create_pool, get_connection, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::schema::{accounts, entity_images};
    use wealthfolio_connect::platform::{
        create_user_platform, delete_user_platform, rename_user_platform, USER_INSTITUTION_KIND,
    };

    async fn setup() -> (PlatformRepository, TestDir) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = dir.path().join("test.db").to_string_lossy().to_string();
        run_migrations(&db_path).unwrap();
        let pool = create_pool(&db_path).unwrap();
        let writer = spawn_writer((*pool).clone()).unwrap();
        (PlatformRepository::new(Arc::clone(&pool), writer), dir)
    }

    fn platform_outbox(repo: &PlatformRepository) -> Vec<(String, String)> {
        use crate::schema::sync_outbox;
        let mut conn = get_connection(&repo.pool).unwrap();
        sync_outbox::table
            .filter(sync_outbox::entity.eq("platform"))
            .select((sync_outbox::entity_id, sync_outbox::op))
            .load(&mut conn)
            .unwrap()
    }

    #[tokio::test]
    async fn a_user_institution_is_created_once_and_synced() {
        let (repo, _dir) = setup().await;

        let created = create_user_platform(&repo, "  My Credit Union ")
            .await
            .unwrap();
        assert!(uuid::Uuid::parse_str(&created.id).is_ok());
        assert_eq!(created.name.as_deref(), Some("My Credit Union"));
        assert_eq!(created.kind, USER_INSTITUTION_KIND);
        assert_eq!(created.external_id, None);
        assert_eq!(
            platform_outbox(&repo),
            [(created.id.clone(), "create".to_string())]
        );

        // The same name, in any case, is the same institution.
        let again = create_user_platform(&repo, "my credit union")
            .await
            .unwrap();
        assert_eq!(again.id, created.id);
        assert_eq!(repo.list().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_connect_platform_with_the_name_is_not_reused_or_synced() {
        // A broker can send a slug without an external id.
        for external_id in [Some("broker-uuid".to_string()), None] {
            let (repo, _dir) = setup().await;
            repo.upsert(Platform {
                id: "QUESTRADE".to_string(),
                name: Some("Questrade".to_string()),
                url: "https://questrade.com".to_string(),
                external_id,
                kind: "BROKERAGE".to_string(),
                website_url: None,
                logo_url: None,
            })
            .await
            .unwrap();

            let own = create_user_platform(&repo, "Questrade").await.unwrap();
            assert_ne!(own.id, "QUESTRADE");
            assert_eq!(platform_outbox(&repo), [(own.id, "create".to_string())]);
        }
    }

    #[tokio::test]
    async fn an_empty_or_too_long_name_is_rejected() {
        let (repo, _dir) = setup().await;
        assert!(create_user_platform(&repo, "   ").await.is_err());
        assert!(create_user_platform(&repo, &"x".repeat(101)).await.is_err());
        assert!(repo.list().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_user_institution_is_renamed_unless_the_name_is_taken() {
        let (repo, _dir) = setup().await;
        let bank = create_user_platform(&repo, "My Bnak").await.unwrap();
        create_user_platform(&repo, "Credit Union").await.unwrap();

        let renamed = rename_user_platform(&repo, &bank.id, " My Bank ")
            .await
            .unwrap();
        assert_eq!(renamed.id, bank.id);
        assert_eq!(renamed.name.as_deref(), Some("My Bank"));
        assert!(platform_outbox(&repo).contains(&(bank.id.clone(), "update".to_string())));

        // Its own name in another case is not taken.
        rename_user_platform(&repo, &bank.id, "MY BANK")
            .await
            .unwrap();
        for refused in ["credit union", "  "] {
            assert!(rename_user_platform(&repo, &bank.id, refused)
                .await
                .is_err());
        }
        assert_eq!(
            repo.get_by_id(&bank.id).unwrap().unwrap().name.as_deref(),
            Some("MY BANK")
        );
    }

    #[tokio::test]
    async fn deleting_a_user_institution_keeps_its_accounts_and_drops_its_logo() {
        let (repo, _dir) = setup().await;
        let bank = create_user_platform(&repo, "My Bank").await.unwrap();
        let mut conn = get_connection(&repo.pool).unwrap();
        conn.batch_execute(&format!(
            "INSERT INTO accounts (id, name, account_type, currency, platform_id)
             VALUES ('checking', 'Checking', 'CASH', 'USD', '{id}');
             INSERT INTO entity_images
                 (id, entity_type, entity_id, role, mime_type, data, sha256, width, height, created_at, updated_at)
             VALUES ('logo', 'platform', '{id}', 'logo', 'image/png', '', 'sha', 1, 1, '', '');",
            id = bank.id
        ))
        .unwrap();

        delete_user_platform(&repo, &bank.id).await.unwrap();

        assert!(repo.list().unwrap().is_empty());
        let linked: Option<String> = accounts::table
            .find("checking")
            .select(accounts::platform_id)
            .first(&mut conn)
            .unwrap();
        assert_eq!(linked, None);
        let images: i64 = entity_images::table.count().get_result(&mut conn).unwrap();
        assert_eq!(images, 0);
        assert!(platform_outbox(&repo).contains(&(bank.id.clone(), "delete".to_string())));
        assert!(delete_user_platform(&repo, &bank.id).await.is_err());
    }

    #[tokio::test]
    async fn a_connect_platform_is_never_renamed_or_deleted() {
        let (repo, _dir) = setup().await;
        repo.upsert(Platform {
            id: "QUESTRADE".to_string(),
            name: Some("Questrade".to_string()),
            url: "https://questrade.com".to_string(),
            external_id: None,
            kind: "BROKERAGE".to_string(),
            website_url: None,
            logo_url: None,
        })
        .await
        .unwrap();

        assert!(rename_user_platform(&repo, "QUESTRADE", "Mine")
            .await
            .is_err());
        assert!(delete_user_platform(&repo, "QUESTRADE").await.is_err());
        let stored = repo.get_by_id("QUESTRADE").unwrap().unwrap();
        assert_eq!(stored.name.as_deref(), Some("Questrade"));
    }
}
