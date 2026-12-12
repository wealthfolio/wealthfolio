// Tauri adapter - Desktop implementation
// This file re-exports all domain-specific modules

import type { RunEnv } from "../types";
import { RunEnvs } from "../types";

// Platform constants from core
export { isTauri, isWeb, logger } from "./core";

/**
 * Runtime environment identifier - always "desktop" for Tauri builds
 */
export const RUN_ENV: RunEnv = RunEnvs.DESKTOP;

// Re-export types and constants from ../types
export type { EventCallback, UnlistenFn, RunEnv, Logger } from "../types";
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
  ExtractedAddon,
  FunctionPermission,
  InstalledAddon,
  Permission,
  MarketDataProviderSetting,
  ProviderCapabilities,
  ImportRunsRequest,
  UpdateThreadRequest,
  UpdateToolResultRequest,
  AppInfo,
  UpdateCheckResult,
  UpdateCheckPayload,
  NativeSheetConfig,
  NativeSheetContent,
  NativeSheetHandlers,
  NativeSheetRow,
  NativeTab,
  NativeTabBarConfig,
  PlatformCapabilities,
  PlatformInfo,
  BackendSyncStateResult,
  BackendEnableSyncResult,
  BackendSyncEngineStatusResult,
  BackendRestoreErrorCode,
  BackendRestoreOperation,
  BackendRestorePhase,
  BackendRestoreRetry,
  BackendSyncCycleResult,
  BackendSyncBackgroundEngineResult,
  BackendSyncSnapshotUploadResult,
  EphemeralKeyPair,
  DataExportResult,
  McpServerStatus,
  AgentAccessStatus,
  AgentAccessToken,
  CreateAgentAccessTokenInput,
  CreatedAgentAccessToken,
  AgentAuditEntry,
  AgentAuditPage,
  AgentAuditQuery,
} from "../types";

// Re-export AI types from features/ai-assistant
export type {
  AiChatModelConfig,
  AiSendMessageRequest,
  AiStreamEvent,
  AiToolCall,
  AiToolResult,
  AiChatMessage,
  AiUsageStats,
  AiThread,
  ThreadPage,
  ListThreadsRequest,
} from "@/features/ai-assistant/types";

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
export * from "../shared/accounts";

// Activity Commands
export * from "../shared/activities";
export { interpretStatement, parseStatement } from "./activities";

// Portfolio Commands
export * from "../shared/portfolio";

// Market Data Commands
export * from "../shared/market-data";

// Custom Provider Commands
export * from "../shared/custom-provider";

// Goal Commands
export * from "../shared/goals";

// Taxonomy Commands
export * from "../shared/taxonomies";

// Alternative Assets Commands
export * from "../shared/alternative-assets";
export * from "../shared/exports";

// Entity Image Commands
export * from "../shared/entity-images";

// Contribution Limits Commands
export * from "../shared/contribution-limits";

// Exchange Rates Commands
export * from "../shared/exchange-rates";

// Spending Categorization Commands
export * from "../shared/spending";

// Secrets Commands
export * from "../shared/secrets";

// Addon Network Commands
export * from "../shared/addon-network";

// Institution Commands
export * from "../shared/institutions";

// Connect Commands (Broker + Device Sync + Auth)
export * from "../shared/connect";

// AI Providers Commands
export * from "../shared/ai-providers";

// AI Thread Commands
export * from "../shared/ai-threads";

// Health Center Commands
export * from "../shared/health";

// Allocation Target Commands
export * from "../shared/allocation-targets";

// Data Export Commands
export { exportDataFile } from "./exports";

// ============================================================================
// Platform-specific modules (different implementations)
// ============================================================================

// Settings Commands (contains platform-specific backupDatabase, etc.)
export {
  getSettings,
  updateSettings,
  isAutoUpdateCheckEnabled,
  backupDatabase,
  deleteDatabaseBackup,
  discardDatabaseBackupImport,
  inspectDatabaseBackup,
  inspectSavedDatabaseBackup,
  restoreDatabaseBackupImport,
  exportDatabaseBackup,
  getDatabaseBackupDownloadUrl,
  listDatabaseBackups,
  openDatabaseBackupFolder,
  getDatabaseEncryptionStatus,
  setDatabaseEncryptionEnabled,
  getAppInfo,
  checkForUpdates,
  installUpdate,
  getPlatform,
} from "./settings";
export type { BackupImportPreview, DatabaseBackup, DatabaseEncryptionStatus } from "./settings";

// Addon Commands (platform-specific)
export {
  extractAddonZip,
  installAddonZip,
  installAddonFile,
  listInstalledAddons,
  toggleAddon,
  uninstallAddon,
  loadAddonForRuntime,
  loadAddonAsset,
  getEnabledAddonsOnStartup,
  getInstalledAddons,
  loadAddon,
  extractAddon,
  installAddon,
  getEnabledAddons,
  checkAddonUpdate,
  checkAllAddonUpdates,
  updateAddon,
  downloadAddonForReview,
  installFromStaging,
  updateAddonNetworkApprovals,
  registerDevAddonManifest,
  unregisterDevAddonManifest,
  clearAddonStaging,
  getAddonRatings,
  submitAddonRating,
  fetchAddonStoreListings,
  getAddonStorageItem,
  setAddonStorageItem,
  deleteAddonStorageItem,
  registerAddonRedirectFlow,
  pollAddonRedirectFlow,
  releaseAddonRedirectFlow,
  postAddonRedirectCallback,
} from "./addons";

// Agent Access Commands (embedded MCP server; PATs are web-only stubs)
export {
  getMcpStatus,
  setMcpEnabled,
  setMcpAutoStart,
  startMcp,
  stopMcp,
  setMcpAuditEnabled,
  listAgentAuditLog,
  purgeAgentAuditLog,
  getAgentAccessStatus,
  listAgentAccessTokens,
  createAgentAccessToken,
  deleteAgentAccessToken,
  updateAgentAccessTokenScopes,
} from "./agent-access";

// AI Streaming (Tauri Channel-based implementation)
export { streamAiChat } from "./ai-streaming";

// Event Listeners (Tauri listen() implementation)
export {
  listenBackButton,
  listenFileDropHover,
  listenFileDrop,
  listenFileDropCancelled,
  listenPortfolioUpdateStart,
  listenPortfolioUpdateComplete,
  listenGoalSummariesUpdated,
  listenDatabaseRestored,
  listenDeviceSyncRestore,
  listenPortfolioUpdateError,
  listenAssetClassificationsChanged,
  listenMarketSyncComplete,
  listenMarketSyncStart,
  listenMarketSyncError,
  listenBrokerSyncStart,
  listenBrokerSyncComplete,
  listenBrokerSyncError,
  listenNavigateToRoute,
  listenDeepLink,
  listenAddonRedirect,
  getCurrentDeepLinks,
} from "./events";

// File Dialogs (Tauri file dialogs)
export {
  openCsvFileDialog,
  openFolderDialog,
  openDatabaseFileDialog,
  openFileSaveDialog,
  saveAppDataFileViaPicker,
  stagePickedDatabaseFileForRestore,
  openUrlInBrowser,
} from "./files";

// Crypto Commands (sync crypto operations)
export {
  syncGenerateRootKey,
  syncDeriveDek,
  syncGenerateKeypair,
  syncComputeSharedSecret,
  syncDeriveSessionKey,
  syncEncrypt,
  syncDecrypt,
  syncGeneratePairingCode,
  syncHashPairingCode,
  syncComputeSas,
  syncGenerateDeviceId,
  syncHmacSha256,
} from "./crypto";

// FIRE Planner (desktop-only feature)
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

// Native navigation (the iOS app's tab bar and list sheets)
export {
  dismissNativeSheet,
  listenNativeSheet,
  listenNativeTabBarHeight,
  listenNativeTabSelected,
  presentNativeSheet,
  selectNativeTab,
  setNativeTabBar,
  setNativeTabBarHidden,
  updateNativeSheet,
} from "./native-navigation";
