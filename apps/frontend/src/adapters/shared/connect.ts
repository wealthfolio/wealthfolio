// Broker / Connect Commands
import type {
  BindSigningKeyResponse,
  ClaimedPairingSession,
  Device,
  PolledPairingKeys,
  PolledPairingSession,
  ResetPortfolioSyncResponse,
  ResetTeamSyncResponse,
  StartedPairingSession,
  SuccessResponse,
  SyncIdentityStatus,
} from "@/features/devices-sync/types";
import type {
  BrokerAccount,
  BrokerConnection,
  BrokerReadinessResponse,
  BrokerRelinkPreview,
  BrokerSyncState,
  CreateBrokerPortalRequest,
  CreateBrokerPortalResponse,
  DestructiveTrustResetRequest,
  DeviceTrustResetResponse,
  EmergencyDisconnectResponse,
  ImportRun,
  PendingBrokerRelink,
  PlansResponse,
  PreviewBrokerRelinkRequest,
  RemoveBrokerConnectionResponse,
  ResolveAmbiguousRelinkActivityRequest,
  ResolveBrokerRelinkRequest,
  ResolveBrokerRelinkResponse,
  UpdateAccountPreferencesResponse,
  UpgradeVaultResponse,
  UserInfo,
} from "@/features/wealthfolio-connect/types";
import type { Account, Activity } from "@/lib/types";
import type {
  BackendEnableSyncResult,
  BackendRestoreApproval,
  BackendRestoreOperation,
  BackendSyncBackgroundEngineResult,
  BackendSyncCycleResult,
  BackendSyncDiagnosticReport,
  BackendSyncEngineStatusResult,
  BackendSyncPairingSourceStatusResult,
  BackendSyncSnapshotUploadResult,
  BackendSyncStateResult,
  BackendSyncUnresolvedActionResult,
  ImportRunsRequest,
  PostLoginBootstrapResult,
} from "../types";

import { invoke } from "./platform";

// ============================================================================
// Broker / Connect Commands
// ============================================================================

export async function syncBrokerData(): Promise<void> {
  return invoke<void>("broker_ingest_run");
}

export async function postLoginBootstrap(): Promise<PostLoginBootstrapResult> {
  return invoke<PostLoginBootstrapResult>("post_login_bootstrap");
}

export async function getSyncedAccounts(): Promise<Account[]> {
  return invoke<Account[]>("get_synced_accounts");
}

export async function listBrokerConnections(): Promise<BrokerConnection[]> {
  return invoke<BrokerConnection[]>("list_broker_connections");
}

export async function listBrokerAccounts(): Promise<BrokerAccount[]> {
  return invoke<BrokerAccount[]>("list_broker_accounts");
}

export async function listBrokerRelinkCandidates(): Promise<PendingBrokerRelink[]> {
  return invoke<PendingBrokerRelink[]>("list_broker_relink_candidates");
}

export async function previewBrokerRelink(
  request: PreviewBrokerRelinkRequest,
): Promise<BrokerRelinkPreview> {
  return invoke<BrokerRelinkPreview>("preview_broker_relink", { request });
}

export async function resolveBrokerRelink(
  request: ResolveBrokerRelinkRequest,
): Promise<ResolveBrokerRelinkResponse> {
  return invoke<ResolveBrokerRelinkResponse>("resolve_broker_relink", { request });
}

export async function resolveAmbiguousRelinkActivity(
  request: ResolveAmbiguousRelinkActivityRequest,
): Promise<Activity> {
  return invoke<Activity>("resolve_ambiguous_relink_activity", { request });
}

export async function getBrokerReadiness(options?: {
  allowSilentUpgrade?: boolean;
}): Promise<BrokerReadinessResponse> {
  return invoke<BrokerReadinessResponse>(
    "get_broker_readiness",
    options?.allowSilentUpgrade !== undefined
      ? { allowSilentUpgrade: options.allowSilentUpgrade }
      : undefined,
  );
}

export async function upgradeBrokerVault(operationId?: string): Promise<UpgradeVaultResponse> {
  return invoke<UpgradeVaultResponse>(
    "upgrade_broker_vault",
    operationId ? { operationId } : undefined,
  );
}

export async function createBrokerPortalUrl(
  request?: CreateBrokerPortalRequest,
): Promise<CreateBrokerPortalResponse> {
  return invoke<CreateBrokerPortalResponse>(
    "create_broker_portal_url",
    request ? { request } : undefined,
  );
}

export async function removeBrokerConnection(
  authorizationId: string,
  operationId?: string,
): Promise<RemoveBrokerConnectionResponse> {
  return invoke<RemoveBrokerConnectionResponse>("remove_broker_connection", {
    authorizationId,
    ...(operationId ? { operationId } : {}),
  });
}

export async function updateBrokerAccountPreferences(
  accountId: string,
  authorizationId: string,
  syncEnabled: boolean,
  operationId?: string,
): Promise<UpdateAccountPreferencesResponse> {
  return invoke<UpdateAccountPreferencesResponse>("update_broker_account_preferences", {
    accountId,
    authorizationId,
    syncEnabled,
    ...(operationId ? { operationId } : {}),
  });
}

export async function emergencyDisconnectAllBrokerages(
  operationId?: string,
): Promise<EmergencyDisconnectResponse> {
  return invoke<EmergencyDisconnectResponse>(
    "emergency_disconnect_all_brokerages",
    operationId ? { operationId } : undefined,
  );
}

export async function getSubscriptionPlans(): Promise<PlansResponse> {
  return invoke<PlansResponse>("get_subscription_plans");
}

export async function getSubscriptionPlansPublic(): Promise<PlansResponse> {
  return invoke<PlansResponse>("get_subscription_plans_public");
}

export async function getUserInfo(): Promise<UserInfo> {
  return invoke<UserInfo>("get_user_info");
}

export async function getBrokerSyncStates(): Promise<BrokerSyncState[]> {
  return invoke<BrokerSyncState[]>("get_broker_ingest_states");
}

export async function getImportRuns(request?: ImportRunsRequest): Promise<ImportRun[]> {
  return invoke<ImportRun[]>("get_data_import_runs", {
    runType: request?.runType,
    limit: request?.limit,
    offset: request?.offset,
  });
}

// ============================================================================
// Device Sync Commands (DeviceEnrollService)
// ============================================================================

export const getDeviceSyncState = async (): Promise<BackendSyncStateResult> => {
  return invoke<BackendSyncStateResult>("get_device_sync_state");
};

export const enableDeviceSync = async (options?: {
  portfolioSyncEnabled?: boolean;
}): Promise<BackendEnableSyncResult> => {
  return invoke<BackendEnableSyncResult>(
    "enable_device_sync",
    options?.portfolioSyncEnabled !== undefined
      ? { portfolioSyncEnabled: options.portfolioSyncEnabled }
      : undefined,
  );
};

export const clearDeviceSyncData = async (): Promise<void> => {
  return invoke<void>("clear_device_sync_data");
};

export const reinitializeDeviceSync = async (): Promise<BackendEnableSyncResult> => {
  return invoke<BackendEnableSyncResult>("reinitialize_device_sync");
};

export const getSyncEngineStatus = async (): Promise<BackendSyncEngineStatusResult> => {
  return invoke<BackendSyncEngineStatusResult>("device_sync_engine_status");
};

export const getPairingSourceStatus = async (): Promise<BackendSyncPairingSourceStatusResult> => {
  return invoke<BackendSyncPairingSourceStatusResult>("device_sync_pairing_source_status");
};

export const syncTriggerCycle = async (): Promise<BackendSyncCycleResult> => {
  return invoke<BackendSyncCycleResult>("device_sync_trigger_cycle");
};

export const deviceSyncStartBackgroundEngine =
  async (): Promise<BackendSyncBackgroundEngineResult> => {
    return invoke<BackendSyncBackgroundEngineResult>("device_sync_start_background_engine");
  };

export const deviceSyncStopBackgroundEngine =
  async (): Promise<BackendSyncBackgroundEngineResult> => {
    return invoke<BackendSyncBackgroundEngineResult>("device_sync_stop_background_engine");
  };

export const deviceSyncGenerateSnapshotNow = async (): Promise<BackendSyncSnapshotUploadResult> => {
  return invoke<BackendSyncSnapshotUploadResult>("device_sync_generate_snapshot_now");
};

export const deviceSyncCancelSnapshotUpload =
  async (): Promise<BackendSyncBackgroundEngineResult> => {
    return invoke<BackendSyncBackgroundEngineResult>("device_sync_cancel_snapshot_upload");
  };

export const setDeviceSyncPaused = async (
  paused: boolean,
): Promise<BackendSyncEngineStatusResult> => {
  return invoke<BackendSyncEngineStatusResult>("device_sync_set_paused", { paused });
};

export const setDevicePortfolioSyncEnabled = async (
  enabled: boolean,
): Promise<BackendSyncEngineStatusResult> => {
  return invoke<BackendSyncEngineStatusResult>("device_sync_set_portfolio_sync_enabled", {
    enabled,
  });
};

export const retryDeviceSyncUnresolved = async (): Promise<BackendSyncUnresolvedActionResult> => {
  return invoke<BackendSyncUnresolvedActionResult>("device_sync_retry_unresolved");
};

export const dismissDeviceSyncUnresolved = async (): Promise<number> => {
  return invoke<number>("device_sync_dismiss_unresolved");
};

export const getDeviceSyncReport = async (): Promise<BackendSyncDiagnosticReport> => {
  return invoke<BackendSyncDiagnosticReport>("device_sync_get_report");
};

export const getDeviceSyncIdentityStatus = async (): Promise<SyncIdentityStatus> => {
  return invoke<SyncIdentityStatus>("device_sync_identity_status");
};

// Device Management Commands
export const getDevice = async (deviceId?: string): Promise<Device> => {
  return invoke<Device>("get_device", { deviceId });
};

export const listDevices = async (scope?: string): Promise<Device[]> => {
  return invoke<Device[]>("list_devices", { scope });
};

export const updateDevice = async (
  deviceId: string,
  displayName: string,
): Promise<SuccessResponse> => {
  return invoke<SuccessResponse>("update_device", { deviceId, displayName });
};

export const deleteDevice = async (deviceId: string): Promise<SuccessResponse> => {
  return invoke<SuccessResponse>("delete_device", { deviceId });
};

export const revokeDevice = async (deviceId: string): Promise<SuccessResponse> => {
  return invoke<SuccessResponse>("revoke_device", { deviceId });
};

export const resetTeamSync = async (reason?: string): Promise<ResetTeamSyncResponse> => {
  return invoke<ResetTeamSyncResponse>("reset_team_sync", { reason });
};

export const resetDeviceTrustRecoverable = async (
  reason?: string,
): Promise<DeviceTrustResetResponse> => {
  return invoke<DeviceTrustResetResponse>(
    "reset_device_trust_recoverable",
    reason ? { reason } : undefined,
  );
};

export const resetDeviceTrustDestructive = async (
  request: DestructiveTrustResetRequest,
): Promise<DeviceTrustResetResponse> => {
  return invoke<DeviceTrustResetResponse>("reset_device_trust_destructive", {
    expectedVaultId: request.expectedVaultId,
    expectedRootEpoch: request.expectedRootEpoch,
    expectedVaultRevision: request.expectedVaultRevision,
    ...(request.reason ? { reason: request.reason } : {}),
    ...(request.operationId ? { operationId: request.operationId } : {}),
  });
};

export const resetPortfolioSyncData = async (): Promise<ResetPortfolioSyncResponse> => {
  return invoke<ResetPortfolioSyncResponse>("reset_portfolio_sync_data");
};

export const bindDeviceSigningKey = async (): Promise<BindSigningKeyResponse> => {
  return invoke<BindSigningKeyResponse>("bind_device_signing_key");
};

// Scoped Rust-owned Pairing Commands
export const startPairingSession = async (): Promise<StartedPairingSession> => {
  return invoke<StartedPairingSession>("start_pairing_session");
};

export const pollPairingSession = async (handleId: string): Promise<PolledPairingSession> => {
  return invoke<PolledPairingSession>("poll_pairing_session", { handleId });
};

export const cancelPairingSession = async (handleId: string): Promise<SuccessResponse> => {
  return invoke<SuccessResponse>("cancel_pairing_session", { handleId });
};

export const claimPairingSession = async (code: string): Promise<ClaimedPairingSession> => {
  return invoke<ClaimedPairingSession>("claim_pairing_session", { code });
};

export const pollPairingKeys = async (handleId: string): Promise<PolledPairingKeys> => {
  return invoke<PolledPairingKeys>("poll_pairing_keys", { handleId });
};

// ============================================================================
// Restore Operation (receiving device)
// ============================================================================

/**
 * Returns the existing operation when one already owns restoration.
 * `newAttempt`: the user asked to finish setup; otherwise a recurring check.
 */
export const startDeviceSyncRestore = async (
  newAttempt: boolean,
): Promise<BackendRestoreOperation | null> => {
  return invoke<BackendRestoreOperation | null>("device_sync_start_restore", { newAttempt });
};

/** Read-only: never starts or advances restoration. */
export const getDeviceSyncRestore = async (): Promise<BackendRestoreOperation | null> => {
  return invoke<BackendRestoreOperation | null>("device_sync_get_restore");
};

export const approveDeviceSyncRestore = async (
  operationId: string,
  approval: BackendRestoreApproval,
  expectedRevision?: number,
): Promise<BackendRestoreOperation> => {
  return invoke<BackendRestoreOperation>("device_sync_approve_restore", {
    operationId,
    approval,
    expectedRevision,
  });
};

export const retryDeviceSyncRestore = async (
  operationId: string,
): Promise<BackendRestoreOperation> => {
  return invoke<BackendRestoreOperation>("device_sync_retry_restore", { operationId });
};

export const cancelDeviceSyncRestore = async (
  operationId: string,
): Promise<BackendRestoreOperation> => {
  return invoke<BackendRestoreOperation>("device_sync_cancel_restore", { operationId });
};

/** Persists decrypted credentials, confirms pairing, and hands restoration to the runtime (null for trust-only pairing). */
export const beginPairingRestore = async (
  handleId: string,
): Promise<BackendRestoreOperation | null> => {
  return invoke<BackendRestoreOperation | null>("device_sync_begin_pairing_restore", { handleId });
};

export const completePairingWithTransfer = async (
  handleId: string,
): Promise<{ success: boolean }> => {
  return invoke<{ success: boolean }>("complete_pairing_with_transfer", { handleId });
};

// ============================================================================
// Wealthfolio Connect Auth Commands
// ============================================================================

export const restoreSyncSession = async (): Promise<{
  accessToken: string;
  refreshToken: string;
}> => {
  return invoke<{ accessToken: string; refreshToken: string }>("restore_sync_session");
};

export const storeSyncSession = async (
  refreshToken: string,
  confirmRebind = false,
): Promise<void> => {
  return invoke<void>("store_sync_session", { refreshToken, confirmRebind });
};

export const clearSyncSession = async (): Promise<void> => {
  return invoke<void>("clear_sync_session");
};

export const getSyncSessionStatus = (): Promise<{ isConfigured: boolean }> => {
  return invoke("get_sync_session_status");
};
