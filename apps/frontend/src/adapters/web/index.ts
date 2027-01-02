// Web adapter - Browser implementation
// This file re-exports shared modules and platform-specific modules

import type { RunEnv } from "../types";
import { RunEnvs } from "../types";

// Platform constants
export { isTauri, isWeb, logger } from "./core";

// Re-export types and constants from shared types
export { RunEnvs } from "../types";
export type {
  AddonFile,
  AddonAsset,
  AddonInstallResult,
  AddonManifest,
  AddonNetworkRequest,
  AddonNetworkResponse,
  AddonUpdateCheckResult,
  AddonUpdateInfo,
  AddonValidationResult,
  AgentAccessStatus,
  AgentAccessToken,
  AgentAuditEntry,
  AgentAuditPage,
  AgentAuditQuery,
  AppInfo,
  BackendEnableSyncResult,
  BackendRestoreApproval,
  BackendRestoreErrorCode,
  BackendRestoreOperation,
  BackendRestorePhase,
  BackendRestoreRetry,
  BackendSyncBackgroundEngineResult,
  BackendSyncCycleResult,
  BackendSyncEngineStatusResult,
  BackendSyncSnapshotUploadResult,
  BackendSyncStateResult,
  CreateAgentAccessTokenInput,
  CreatedAgentAccessToken,
  DataExportResult,
  EventCallback,
  ExtractedAddon,
  FunctionPermission,
  ImportRunsRequest,
  InstalledAddon,
  Logger,
  MarketDataProviderSetting,
  McpServerStatus,
  NativePull,
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeSheetRow,
  NativeTab,
  NativeTabBarConfig,
  NativeTabBarHandlers,
  Permission,
  PlatformCapabilities,
  PlatformInfo,
  ProviderCapabilities,
  RunEnv,
  UnlistenFn,
  UpdateCheckPayload,
  UpdateCheckResult,
  UpdateThreadRequest,
  UpdateToolResultRequest,
} from "../types";

// Re-export AI types from features/ai-assistant
export type {
  AiChatMessage,
  AiChatModelConfig,
  AiSendMessageRequest,
  AiStreamEvent,
  AiThread,
  AiToolCall,
  AiToolResult,
  AiUsageStats,
  ListThreadsRequest,
  ThreadPage,
} from "@/features/ai-assistant/types";

/**
 * Runtime environment identifier - always "web" for web builds
 */
export const RUN_ENV: RunEnv = RunEnvs.WEB;

// ============================================================================
// Shared domain modules (identical logic for both platforms)
// ============================================================================

// Portfolio Commands
export {
  createPortfolio,
  deletePortfolio,
  getPortfolios,
  updatePortfolioEntry,
} from "../shared/portfolios";

// Account Commands
export { createAccount, deleteAccount, getAccounts, updateAccount } from "../shared/accounts";

// Activity Commands
export {
  checkActivitiesImport,
  checkExistingDuplicates,
  createActivity,
  deleteImportTemplate,
  deleteActivity,
  getImportTemplate,
  getBrokerSyncProfile,
  findTransferMatchCandidates,
  convertToInternalTransfer,
  reviewConvertToTransferSplitEffects,
  getTransferPairForActivity,
  getAccountImportMapping,
  linkAccountTemplate,
  linkTransferActivities,
  linkTransferPairs,
  reviewTransferMatches,
  unlinkTransferActivities,
  getActivities,
  importActivities,
  listImportTemplates,
  previewImportAssets,
  saveAccountImportMapping,
  saveBrokerSyncProfileRules,
  saveImportTemplate,
  saveInternalTransferPair,
  saveActivities,
  searchActivities,
  updateActivity,
  reviewActivitiesSplitEffects,
  reviewInternalTransferPairSplitEffects,
} from "../shared/activities";
export { interpretStatement, parseStatement } from "./activities";

// Goal Commands
export {
  createGoal,
  deleteGoal,
  deleteGoalPlan,
  getGoal,
  getGoalFunding,
  getGoalPlan,
  getGoals,
  getRetirementOverview,
  getSaveUpOverview,
  previewSaveUpOverview,
  refreshAllGoalSummaries,
  refreshGoalSummary,
  saveGoalFunding,
  saveGoalPlan,
  updateGoal,
} from "../shared/goals";

// Secrets Commands
export {
  deleteAddonSecret,
  deleteSecret,
  getAddonSecret,
  getSecret,
  setAddonSecret,
  setSecret,
} from "../shared/secrets";

// Addon Network Commands
export { addonNetworkRequest } from "../shared/addon-network";

// Taxonomy Commands
export {
  assignAssetToCategory,
  createCategory,
  createTaxonomy,
  deleteCategory,
  deleteTaxonomy,
  exportTaxonomyJson,
  getAssetTaxonomyAssignments,
  getMigrationStatus,
  getTaxonomies,
  getTaxonomy,
  importTaxonomyJson,
  migrateLegacyClassifications,
  moveCategory,
  replaceAssetTaxonomyAssignments,
  removeAssetTaxonomyAssignment,
  updateCategory,
  updateTaxonomy,
} from "../shared/taxonomies";

// Portfolio Commands
export {
  calculateAccountsSimplePerformance,
  calculatePerformanceHistory,
  calculatePerformanceSummary,
  calculatePerformanceSummaries,
  checkHoldingsImport,
  deleteSnapshot,
  getAccountBalances,
  getAssetHoldings,
  getAssetHoldingsScope,
  getAssetLots,
  getHistoricalValuations,
  getHolding,
  getHoldings,
  getHoldingsList,
  getHoldingsByAllocation,
  getIncomeSummary,
  getCurrentValuation,
  getLatestValuations,
  getPortfolioAllocations,
  getRealizedSales,
  getSnapshotByDate,
  getSnapshots,
  importHoldingsCsv,
  performanceSummaryScopeKey,
  recalculatePortfolio,
  saveManualHoldings,
  updatePortfolio,
} from "../shared/portfolio";

// Market Data Commands
export {
  checkQuotesImport,
  createAsset,
  deleteAsset,
  deleteQuote,
  fetchDividends,
  getAssetProfile,
  getAssets,
  getExchanges,
  getLatestQuotes,
  getMarketDataProviders,
  getMarketDataProviderSettings,
  getQuoteHistory,
  importManualQuotes,
  resolveSymbolQuote,
  searchTicker,
  syncHistoryQuotes,
  syncMarketData,
  resetProviderHistory,
  resetAllProviderHistory,
  updateAssetProfile,
  updateMarketDataProviderSettings,
  updateQuote,
  updateQuoteMode,
} from "../shared/market-data";

// Custom Provider Commands
export {
  getCustomProviders,
  createCustomProvider,
  updateCustomProvider,
  deleteCustomProvider,
  testCustomProviderSource,
} from "../shared/custom-provider";

// Contribution Limits Commands
export {
  calculateDepositsForLimit,
  createContributionLimit,
  deleteContributionLimit,
  getContributionLimit,
  updateContributionLimit,
  getContributionLimitDetails,
  setContributionActivityExcluded,
} from "../shared/contribution-limits";

// Exchange Rates Commands
export {
  addExchangeRate,
  deleteExchangeRate,
  getExchangeRates,
  getExchangeRatesForDates,
  updateExchangeRate,
} from "../shared/exchange-rates";

// Spending Categorization Commands
export {
  createCategorizationRule,
  deleteCategorizationRule,
  getSpendCategories,
  isSpendingEnabled,
  listCategorizationRules,
  previewCategorizationRule,
  previewCategorizationRuleCounts,
  rerunCategorizationRules,
  rerunCategorizationRulesDetailed,
  SPEND_CATEGORY_KIND_TO_TAXONOMY_ID,
  TAXONOMY_ID_TO_SPEND_CATEGORY_KIND,
  updateCategorizationRule,
  upsertCategorizationRule,
} from "../shared/spending";

// Alternative Assets Commands
export {
  createAlternativeAsset,
  deleteAlternativeAsset,
  getAlternativeHoldings,
  applyLoanAction,
  calculateLoan,
  getLoanPayments,
  linkLoanPayment,
  previewLoanTerms,
  recalculateLoan,
  getNetWorth,
  getNetWorthHistory,
  linkLiability,
  unlinkLiability,
  updateAlternativeAssetMetadata,
  updateAlternativeAssetValuation,
} from "../shared/alternative-assets";

// Entity Image Commands
export {
  deleteEntityImage,
  getEntityImage,
  listEntityImages,
  setEntityImage,
} from "../shared/entity-images";

// Institution Commands
export {
  createInstitution,
  deleteInstitution,
  getInstitutions,
  renameInstitution,
} from "../shared/institutions";

// Connect Commands (Broker + Device Sync + Auth)
export {
  approveDeviceSyncRestore,
  beginPairingRestore,
  cancelDeviceSyncRestore,
  cancelPairingSession,
  claimPairingSession,
  clearDeviceSyncData,
  clearSyncSession,
  createBrokerPortalUrl,
  emergencyDisconnectAllBrokerages,
  getBrokerReadiness,
  getSyncSessionStatus,
  completePairingWithTransfer,
  deleteDevice,
  deviceSyncCancelSnapshotUpload,
  getDeviceSyncIdentityStatus,
  getDeviceSyncReport,
  dismissDeviceSyncUnresolved,
  retryDeviceSyncUnresolved,
  setDeviceSyncPaused,
  setDevicePortfolioSyncEnabled,
  deviceSyncGenerateSnapshotNow,
  deviceSyncStartBackgroundEngine,
  deviceSyncStopBackgroundEngine,
  enableDeviceSync,
  getBrokerSyncStates,
  getDevice,
  getDeviceSyncRestore,
  getDeviceSyncState,
  getImportRuns,
  getPairingSourceStatus,
  getSubscriptionPlans,
  getSubscriptionPlansPublic,
  getSyncedAccounts,
  getSyncEngineStatus,
  getUserInfo,
  listBrokerAccounts,
  listBrokerConnections,
  listBrokerRelinkCandidates,
  pollPairingKeys,
  pollPairingSession,
  postLoginBootstrap,
  previewBrokerRelink,
  bindDeviceSigningKey,
  listDevices,
  reinitializeDeviceSync,
  removeBrokerConnection,
  resetDeviceTrustDestructive,
  resetDeviceTrustRecoverable,
  resetPortfolioSyncData,
  resetTeamSync,
  resolveAmbiguousRelinkActivity,
  resolveBrokerRelink,
  restoreSyncSession,
  retryDeviceSyncRestore,
  revokeDevice,
  startDeviceSyncRestore,
  startPairingSession,
  storeSyncSession,
  syncBrokerData,
  syncTriggerCycle,
  updateBrokerAccountPreferences,
  updateDevice,
  upgradeBrokerVault,
} from "../shared/connect";

// AI Providers Commands
export {
  getAiProviders,
  listAiModels,
  setDefaultAiProvider,
  updateAiProviderSettings,
} from "../shared/ai-providers";

// AI Threads Commands
export {
  addAiThreadTag,
  deleteAiThread,
  getAiThread,
  getAiThreadMessages,
  getAiThreadTags,
  listAiThreads,
  removeAiThreadTag,
  updateAiThread,
  updateToolResult,
} from "../shared/ai-threads";

// Health Center Commands
export {
  dismissHealthIssue,
  executeHealthFix,
  getDismissedHealthIssues,
  getHealthConfig,
  getHealthStatus,
  restoreHealthIssue,
  runHealthChecks,
  updateHealthConfig,
} from "../shared/health";

// Allocation Target Commands
export {
  archiveAllocationTarget,
  calculateAllocationWorksheet,
  canonicalizeEligibleAssetIds,
  createAllocationTarget,
  deleteAllocationTarget,
  generateCalculatedAdjustments,
  getAllocationTargetDrift,
  getAllocationTarget,
  listAllocationTargetWeights,
  listAllocationTargets,
  listTargetConstraints,
  saveAllocationTargetWeights,
  saveAllocationTargetWithWeights,
  saveTargetConstraints,
  updateAllocationTarget,
} from "../shared/allocation-targets";

// Data Export Commands
export { exportDataFile } from "./exports";
export { getDataExportSummary } from "../shared/exports";

// ============================================================================
// Platform-specific modules (different implementations for web vs desktop)
// ============================================================================

// Agent Access Commands (PATs + audit log; MCP server controls are desktop-only stubs)
export {
  createAgentAccessToken,
  getAgentAccessStatus,
  getMcpStatus,
  listAgentAccessTokens,
  listAgentAuditLog,
  purgeAgentAuditLog,
  deleteAgentAccessToken,
  updateAgentAccessTokenScopes,
  setMcpAuditEnabled,
  setMcpEnabled,
  setMcpAutoStart,
  startMcp,
  stopMcp,
} from "./agent-access";

// AI Streaming (web-specific HTTP fetch implementation)
export { streamAiChat } from "./ai-streaming";

// Event Listeners (web-specific SSE implementation)
export {
  listenAssetClassificationsChanged,
  listenBackButton,
  listenBrokerSyncComplete,
  listenBrokerSyncError,
  listenBrokerSyncStart,
  listenDatabaseRestored,
  listenDeepLink,
  listenAddonRedirect,
  listenDeviceSyncPullComplete,
  listenDeviceSyncRestore,
  getCurrentDeepLinks,
  listenFileDrop,
  listenFileDropCancelled,
  listenFileDropHover,
  listenMarketSyncComplete,
  listenMarketSyncError,
  listenMarketSyncStart,
  listenNavigateToRoute,
  listenPortfolioUpdateComplete,
  listenGoalSummariesUpdated,
  listenPortfolioUpdateError,
  listenPortfolioUpdateStart,
} from "./events";

// File Dialogs (web-specific implementations)
export {
  openCsvFileDialog,
  openDatabaseFileDialog,
  openFileSaveDialog,
  openFolderDialog,
  saveAppDataFileViaPicker,
  stagePickedDatabaseFileForRestore,
  openUrlInBrowser,
} from "./files";

// Settings Commands (web-specific API for backups and updates)
export {
  backupDatabase,
  checkForUpdates,
  deleteDatabaseBackup,
  discardDatabaseBackupImport,
  inspectDatabaseBackup,
  inspectSavedDatabaseBackup,
  restoreDatabaseBackupImport,
  exportDatabaseBackup,
  getAppInfo,
  getDatabaseBackupDownloadUrl,
  getPlatform,
  getSettings,
  installUpdate,
  isAutoUpdateCheckEnabled,
  listDatabaseBackups,
  openDatabaseBackupFolder,
  getDatabaseEncryptionStatus,
  setDatabaseEncryptionEnabled,
  updateSettings,
} from "./settings";
export type { BackupImportPreview, DatabaseBackup, DatabaseEncryptionStatus } from "./settings";

// Addon Commands (web-specific implementations)
export {
  checkAddonUpdate,
  checkAllAddonUpdates,
  clearAddonStaging,
  deleteAddonStorageItem,
  downloadAddonForReview,
  extractAddon,
  extractAddonZip,
  fetchAddonStoreListings,
  getAddonRatings,
  getAddonStorageItem,
  getEnabledAddons,
  getEnabledAddonsOnStartup,
  getInstalledAddons,
  installAddon,
  installAddonFile,
  installAddonZip,
  installFromStaging,
  listInstalledAddons,
  loadAddon,
  loadAddonForRuntime,
  loadAddonAsset,
  setAddonStorageItem,
  submitAddonRating,
  toggleAddon,
  uninstallAddon,
  updateAddon,
  updateAddonNetworkApprovals,
  registerDevAddonManifest,
  unregisterDevAddonManifest,
  registerAddonRedirectFlow,
  pollAddonRedirectFlow,
  releaseAddonRedirectFlow,
  postAddonRedirectCallback,
} from "./addons";

// FIRE Planner (desktop-only — stubs throw at runtime)
export {
  calculateRetirementProjection,
  runRetirementDecisionSensitivityMap,
  runRetirementMonteCarlo,
  runRetirementScenarioAnalysis,
  runRetirementSorr,
  runRetirementStressTests,
} from "./fire-planner";

export {
  cloudBackupAction,
  captureCloudBackup,
  type CloudBackupStatus,
  type CloudBackupCaptureStatus,
  type CloudBackupPoint,
  type CloudBackupOperation,
} from "../shared/cloud-backups";
export { downloadCloudBackup, previewCloudBackupRestore } from "./cloud-backups";

// Household Balance Sharing Commands
export {
  getHouseholdSharedNetWorth,
  startHouseholdPartnerPairing,
  claimHouseholdPartnerPairing,
  pollHouseholdPartnerPairing,
  updateHouseholdSharedAccounts,
  publishHouseholdSharedBalances,
  revokeHouseholdShareGrant,
} from "../shared/household-sharing";
export type {
  SharedAccountOwnership,
  SharedAccountValuationStatus,
  HouseholdGrantDirection,
  SharedAccountSelectionInput,
  PublisherAccountConfig,
  HouseholdMemberStatus,
  EligibleShareAccountDto,
  HouseholdConvertedAccountView,
  HouseholdGrantView,
  HouseholdSharedNetWorthView,
  HouseholdPairingStartResult,
  HouseholdPairingClaimResult,
  HouseholdPairingPollResult,
  PublishHouseholdBalancesResult,
} from "../shared/household-sharing";

// Native navigation (the iOS app's tab bar, list sheets and pull to refresh)
export {
  dismissNativeSheet,
  finishNativeRefresh,
  followNativePull,
  presentNativeSheet,
  selectNativeTab,
  setNativeTabBar,
  setNativeTabBarHidden,
  updateNativeSheet,
} from "./native-navigation";
