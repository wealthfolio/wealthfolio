//! Health check implementations.
//!
//! This module contains the individual health check implementations:
//! - Price staleness check
//! - Quote sync error check
//! - FX integrity check
//! - Classification completeness check
//! - Data consistency check
//! - Account configuration check
//! - Split asset identity check
//! - Option expiry check

pub mod account_configuration;
pub mod classification;
pub mod data_consistency;
pub mod fx_integrity;
pub mod option_expiry;
pub mod price_staleness;
pub mod quote_sync;
pub mod split_asset_identity;
pub mod transfer_integrity;

// Re-export check implementations
pub use account_configuration::AccountConfigurationCheck;
pub use classification::ClassificationCheck;
pub use data_consistency::DataConsistencyCheck;
pub use fx_integrity::FxIntegrityCheck;
pub use option_expiry::OptionExpiryCheck;
pub use price_staleness::PriceStalenessCheck;
pub use quote_sync::QuoteSyncCheck;
pub use split_asset_identity::SplitAssetIdentityCheck;
pub use transfer_integrity::TransferIntegrityCheck;

// Re-export data types used by checks
pub use account_configuration::UnconfiguredAccountInfo;
pub use classification::{LegacyMigrationInfo, UnclassifiedAssetInfo};
pub use data_consistency::{ConsistencyIssueInfo, ConsistencyIssueType, ValuationIssueReason};
pub use fx_integrity::{FxConflictInfo, FxPairInfo};
pub use price_staleness::AssetHoldingInfo;
pub use quote_sync::QuoteSyncErrorInfo;
pub use split_asset_identity::{
    find_split_asset_pairs, is_mergeable_split_twin, SplitAssetPair, SplitAssetSide,
    SuspectedDuplicateTrade,
};
pub use transfer_integrity::{InvalidTransferGroupInfo, TransferLegDetail};

// Re-export data gathering functions
pub use classification::{gather_legacy_migration_status, gather_unclassified_assets};
pub use quote_sync::gather_quote_sync_errors;
