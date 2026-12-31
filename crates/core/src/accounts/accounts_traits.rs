//! Account repository and service traits.
//!
//! These traits define the contract for account operations without any
//! database-specific types, allowing for different storage implementations.

use async_trait::async_trait;

use super::accounts_model::{Account, AccountUpdate, BrokerAccountBinding, NewAccount};
use crate::errors::{DatabaseError, Error, Result};

/// Trait defining the contract for Account repository operations.
///
/// Implementations of this trait handle the persistence of account data.
/// The trait is database-agnostic - storage-specific details are handled
/// by concrete implementations.
#[async_trait]
pub trait AccountRepositoryTrait: Send + Sync {
    /// Creates a new account.
    ///
    /// The implementation handles transaction management internally.
    async fn create(&self, new_account: NewAccount) -> Result<Account>;

    /// Updates an existing account.
    async fn update(&self, account_update: AccountUpdate) -> Result<Account>;

    /// Rebinds a permanent Wealthfolio account to an external broker feed.
    ///
    /// Preserves the account's permanent ID, user customizations, and history,
    /// enforces single-owner `(provider, provider_account_id)` binding, and clears
    /// stale local `brokers_sync_state` cursors whenever the feed identity changes.
    async fn rebind_broker_account(
        &self,
        _account_id: &str,
        _binding: BrokerAccountBinding,
    ) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "rebind_broker_account is not implemented for this repository".to_string(),
        )))
    }

    /// Detaches an account from its active broker feed (`provider_account_id = NULL`)
    /// and clears its local `brokers_sync_state`, while retaining `provider`,
    /// `platform_id`, `meta` (including `institution_account_id`), and all local history.
    async fn detach_broker_account(&self, _account_id: &str) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "detach_broker_account is not implemented for this repository".to_string(),
        )))
    }

    /// Backfills missing `institution_account_id` in `accounts.meta` locally on an
    /// already-matched broker account without emitting a sync event, overwriting user edits,
    /// or clearing cursors. Verifies `provider_account_id` still matches `expected_provider_account_id`.
    async fn backfill_broker_identity(
        &self,
        _account_id: &str,
        _expected_provider_account_id: &str,
        _institution_account_id: Option<String>,
    ) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "backfill_broker_identity is not implemented for this repository".to_string(),
        )))
    }

    /// Deletes an account by its ID.
    ///
    /// Returns the number of deleted records.
    async fn delete(&self, account_id: &str) -> Result<usize>;

    /// Retrieves an account by its ID.
    fn get_by_id(&self, account_id: &str) -> Result<Account>;

    /// Lists accounts with optional filters.
    ///
    /// # Arguments
    /// * `is_active_filter` - If Some, filter by active status
    /// * `is_archived_filter` - If Some, filter by archived status
    /// * `account_ids` - If Some, filter to only these account IDs
    fn list(
        &self,
        is_active_filter: Option<bool>,
        is_archived_filter: Option<bool>,
        account_ids: Option<&[String]>,
    ) -> Result<Vec<Account>>;
}

/// Trait defining the contract for Account service operations.
///
/// The service layer handles business logic and coordinates between
/// repositories and other services.
#[async_trait]
pub trait AccountServiceTrait: Send + Sync {
    /// Creates a new account with business validation.
    async fn create_account(&self, new_account: NewAccount) -> Result<Account>;

    /// Updates an existing account with business validation.
    async fn update_account(&self, account_update: AccountUpdate) -> Result<Account>;

    /// Rebinds an existing permanent account to a broker feed.
    async fn rebind_broker_account(
        &self,
        _account_id: &str,
        _binding: BrokerAccountBinding,
    ) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "rebind_broker_account is not implemented for this service".to_string(),
        )))
    }

    /// Detaches an account from its active broker feed while preserving institution identity.
    async fn detach_broker_account(&self, _account_id: &str) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "detach_broker_account is not implemented for this service".to_string(),
        )))
    }

    /// Backfills missing `institution_account_id` locally in `accounts.meta` on an already-linked
    /// account when its binding still matches `expected_provider_account_id`.
    async fn backfill_broker_identity(
        &self,
        _account_id: &str,
        _expected_provider_account_id: &str,
        _institution_account_id: Option<String>,
    ) -> Result<Account> {
        Err(Error::Database(DatabaseError::Internal(
            "backfill_broker_identity is not implemented for this service".to_string(),
        )))
    }

    /// Deletes an account and handles related cleanup.
    async fn delete_account(&self, account_id: &str) -> Result<()>;

    /// Retrieves an account by ID.
    fn get_account(&self, account_id: &str) -> Result<Account>;

    /// Lists accounts with optional filters.
    fn list_accounts(
        &self,
        is_active_filter: Option<bool>,
        is_archived_filter: Option<bool>,
        account_ids: Option<&[String]>,
    ) -> Result<Vec<Account>>;

    /// Gets all accounts regardless of status.
    fn get_all_accounts(&self) -> Result<Vec<Account>>;

    /// Gets only active accounts.
    fn get_active_accounts(&self) -> Result<Vec<Account>>;

    /// Gets accounts by a list of IDs.
    fn get_accounts_by_ids(&self, account_ids: &[String]) -> Result<Vec<Account>>;

    /// Returns all non-archived accounts (for aggregates/history)
    fn get_non_archived_accounts(&self) -> Result<Vec<Account>>;

    /// Returns active, non-archived accounts (for UI selectors)
    fn get_active_non_archived_accounts(&self) -> Result<Vec<Account>>;

    /// Returns the configured base currency if available.
    fn get_base_currency(&self) -> Option<String>;
}
