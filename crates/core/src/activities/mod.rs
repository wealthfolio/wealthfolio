//! Activities module - domain models, services, and traits.

mod activities_constants;
mod activities_errors;
mod activities_model;
mod activities_service;
mod activities_traits;
mod activity_cash_migration;
mod cash_balances;
mod charges;
mod compiler;
mod conversion_pairs;
mod csv_parser;
mod idempotency;
mod import_run_model;
mod ofx_reader;
mod statement_import;
mod transfer_pairs;
mod xlsx_reader;

#[cfg(test)]
pub(crate) mod activities_service_tests;

#[cfg(test)]
mod activities_model_tests;

pub use activities_constants::*;
pub use activities_errors::ActivityError;
pub use activities_model::import_type;
pub use activities_model::{
    effective_activity_type, stored_description, stored_type_override, type_override,
    validate_payee_length, MAX_PAYEE_NAME_CHARS,
};
pub use activities_model::{
    into_field_mapping_values, normalize_context_kind_value, parse_decimal_string_tolerant,
    Activity, ActivityBulkIdentifierMapping, ActivityBulkMutationError,
    ActivityBulkMutationRequest, ActivityBulkMutationResult, ActivityDetails,
    ActivityFinalCashMigrationResult, ActivityFinalCashMigrationUpdate,
    ActivityFinalCashMigrationWriteResult, ActivityImport, ActivitySearchResponse,
    ActivitySearchResponseMeta, ActivitySplitEffect, ActivityStatus, ActivityType, ActivityUpdate,
    ActivityUpdatePreview, ActivityUpsert, AmbiguousRelinkActivityResolution, AssetResolutionInput,
    BrokerActivityProfileConfig, BrokerActivitySourceReassociation, BrokerProfileScope,
    BrokerSyncProfileData, BulkUpsertResult, CashBalanceScope, ConvertToTransferRequest,
    FieldMappingValue, ImportActivitiesResult, ImportActivitiesSummary, ImportAssetCandidate,
    ImportAssetPreviewItem, ImportAssetPreviewStatus, ImportMapping, ImportMappingData,
    ImportTemplate, ImportTemplateData, ImportTemplateScope, ImportedActivityIdentity, IncomeData,
    InternalTransferPairRequest, InternalTransferPairResponse, LinkTransferPairsResult,
    LinkedTransfer, LinkedTransferPair, NewActivity, PrepareActivitiesResult,
    PreviewedActivityUpdate, SaveBrokerSyncProfileRulesRequest, Sort, TemplateKind,
    TransferMatchCandidate, TransferMatchCandidateRequest, TransferMatchReason,
    TransferMatchReview, TransferMatchWarning, TransferPairLinkError, TransferPairLinkRequest,
    UnlinkedTransfer, UnlinkedTransfers, UnlinkedTransfersRequest,
};
pub use activities_service::ActivityService;
pub use activities_traits::{ActivityRepositoryTrait, ActivityServiceTrait};
pub use activity_cash_migration::{
    get_final_cash_migration_status, rebuild_pending_final_cash_accounts,
    record_final_cash_rebuild_attempt, run_final_cash_migration, ActivityFinalCashMigrationStatus,
};
pub use cash_balances::{
    application_order, running_cash_balances, shows_cash_balance, shows_running_cash_balance,
    ActivityCashBalance, CashLedgerActivity,
};
pub use charges::{ActivityCharge, ActivityChargeCategory, CHARGES_METADATA_KEY};
pub use compiler::{ActivityCompiler, DefaultActivityCompiler};
pub use conversion_pairs::{is_conversion_row, ConversionPair, ConversionPairResolution};
pub use csv_parser::{parse_statement, ParseConfig, ParseError, ParsedStatement, StatementAccount};
pub use idempotency::{
    compute_activity_idempotency_key, compute_idempotency_key,
    compute_source_record_idempotency_key, generate_manual_idempotency_key,
    idempotency_activity_type, idempotency_text, IdempotencyText,
};
pub use import_run_model::{
    ImportRun, ImportRunMode, ImportRunRepositoryTrait, ImportRunStatus, ImportRunSummary,
    ImportRunType, ReviewMode,
};
pub use ofx_reader::OfxRefusal;
pub use statement_import::{
    importer_for_template, interpret_statement, GenericMapperConfig, InterpretDiagnostic,
    InterpretStatementRequest, InterpretedActivity, InterpretedStatement, ValueDiagnostic,
    SCHWAB_TEMPLATE_ID, WEALTHSIMPLE_TEMPLATE_ID,
};
pub use transfer_pairs::{
    is_contribution_neutral_same_account_cash_fx_conversion, is_same_account_cash_fx_conversion,
    InvalidTransferGroup, TransferLinkState, TransferPair, TransferPairResolution,
};
