// Broker Service
// API commands for broker connections, sync, subscriptions, and user info
// ========================================================================

import {
  logger,
  syncBrokerData as syncBrokerDataAdapter,
  getSyncedAccounts as getSyncedAccountsAdapter,
  getInstitutions as getInstitutionsAdapter,
  listBrokerConnections as listBrokerConnectionsAdapter,
  listBrokerAccounts as listBrokerAccountsAdapter,
  getBrokerReadiness as getBrokerReadinessAdapter,
  upgradeBrokerVault as upgradeBrokerVaultAdapter,
  createBrokerPortalUrl as createBrokerPortalUrlAdapter,
  removeBrokerConnection as removeBrokerConnectionAdapter,
  updateBrokerAccountPreferences as updateBrokerAccountPreferencesAdapter,
  emergencyDisconnectAllBrokerages as emergencyDisconnectAllBrokeragesAdapter,
  getSubscriptionPlans as getSubscriptionPlansAdapter,
  getSubscriptionPlansPublic as getSubscriptionPlansPublicAdapter,
  getUserInfo as getUserInfoAdapter,
  getBrokerSyncStates as getBrokerSyncStatesAdapter,
  getImportRuns as getImportRunsAdapter,
  listBrokerRelinkCandidates as listBrokerRelinkCandidatesAdapter,
  previewBrokerRelink as previewBrokerRelinkAdapter,
  resolveBrokerRelink as resolveBrokerRelinkAdapter,
  resolveAmbiguousRelinkActivity as resolveAmbiguousRelinkActivityAdapter,
} from "@/adapters";
import type { Account, Activity, Institution } from "@/lib/types";
import type {
  BrokerConnection,
  BrokerAccount,
  BrokerReadinessResponse,
  BrokerRelinkPreview,
  CreateBrokerPortalRequest,
  CreateBrokerPortalResponse,
  EmergencyDisconnectResponse,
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
  BrokerSyncState,
  ImportRun,
} from "../types";

// ─────────────────────────────────────────────────────────────────────────────
// Broker Sync
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Sync broker data from the cloud to the local database.
 * Works on both desktop (Tauri) and web platforms:
 * - Triggers sync via command (returns immediately)
 * - Global event listener handles toast notifications via SSE events
 */
export const syncBrokerData = async (): Promise<void> => {
  await syncBrokerDataAdapter();
};

export const getSyncedAccounts = async (): Promise<Account[]> => {
  try {
    return await getSyncedAccountsAdapter();
  } catch (error) {
    logger.error("Error getting synced accounts.");
    throw error;
  }
};

export const getInstitutions = async (): Promise<Institution[]> => {
  try {
    return await getInstitutionsAdapter();
  } catch (error) {
    logger.error("Error getting platforms.");
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// Broker Connections
// ─────────────────────────────────────────────────────────────────────────────

export const listBrokerConnections = async (): Promise<BrokerConnection[]> => {
  try {
    return await listBrokerConnectionsAdapter();
  } catch (error) {
    logger.error("Error listing broker connections.");
    throw error;
  }
};

export const listBrokerAccounts = async (): Promise<BrokerAccount[]> => {
  try {
    return await listBrokerAccountsAdapter();
  } catch (error) {
    logger.error("Error listing broker accounts.");
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// Device-Authorized Brokerage v2 Readiness & Management
// ─────────────────────────────────────────────────────────────────────────────

export const getBrokerReadiness = async (options?: {
  allowSilentUpgrade?: boolean;
}): Promise<BrokerReadinessResponse> => {
  try {
    return await getBrokerReadinessAdapter(options);
  } catch (error) {
    logger.error("Error getting broker readiness.");
    throw error;
  }
};

export const upgradeBrokerVault = async (operationId?: string): Promise<UpgradeVaultResponse> => {
  try {
    return await upgradeBrokerVaultAdapter(operationId);
  } catch (error) {
    logger.error("Error upgrading broker vault.");
    throw error;
  }
};

export const createBrokerPortalUrl = async (
  request?: CreateBrokerPortalRequest,
): Promise<CreateBrokerPortalResponse> => {
  try {
    return await createBrokerPortalUrlAdapter(request);
  } catch (error) {
    logger.error("Error creating broker portal URL.");
    throw error;
  }
};

export const removeBrokerConnection = async (
  authorizationId: string,
  operationId?: string,
): Promise<RemoveBrokerConnectionResponse> => {
  try {
    return await removeBrokerConnectionAdapter(authorizationId, operationId);
  } catch (error) {
    logger.error("Error removing broker connection.");
    throw error;
  }
};

export const updateBrokerAccountPreferences = async (
  accountId: string,
  authorizationId: string,
  syncEnabled: boolean,
  operationId?: string,
): Promise<UpdateAccountPreferencesResponse> => {
  try {
    return await updateBrokerAccountPreferencesAdapter(
      accountId,
      authorizationId,
      syncEnabled,
      operationId,
    );
  } catch (error) {
    logger.error("Error updating broker account preferences.");
    throw error;
  }
};

export const emergencyDisconnectAllBrokerages = async (
  operationId?: string,
): Promise<EmergencyDisconnectResponse> => {
  try {
    return await emergencyDisconnectAllBrokeragesAdapter(operationId);
  } catch (error) {
    logger.error("Error disconnecting all brokerages.");
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// Subscription Plans
// ─────────────────────────────────────────────────────────────────────────────

export const getSubscriptionPlans = async (): Promise<PlansResponse> => {
  try {
    return await getSubscriptionPlansAdapter();
  } catch (error) {
    logger.error(`Error getting subscription plans: ${error}`);
    throw error;
  }
};

export const getSubscriptionPlansPublic = async (): Promise<PlansResponse> => {
  try {
    return await getSubscriptionPlansPublicAdapter();
  } catch (error) {
    logger.error(`Error getting subscription plans (public): ${error}`);
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// User Info
// ─────────────────────────────────────────────────────────────────────────────

export const getUserInfo = async (): Promise<UserInfo> => {
  try {
    return await getUserInfoAdapter();
  } catch (error) {
    logger.error(`Error getting user info: ${error}`);
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// Sync State & Import Runs
// ─────────────────────────────────────────────────────────────────────────────

export const getBrokerSyncStates = async (): Promise<BrokerSyncState[]> => {
  try {
    return await getBrokerSyncStatesAdapter();
  } catch (error) {
    logger.error("Error getting broker sync states.");
    throw error;
  }
};

export const getImportRuns = async (
  runType?: string,
  limit?: number,
  offset?: number,
): Promise<ImportRun[]> => {
  try {
    return await getImportRunsAdapter({ runType, limit, offset });
  } catch (error) {
    logger.error("Error getting import runs.");
    throw error;
  }
};

// ─────────────────────────────────────────────────────────────────────────────
// Broker Account Relinking & Duplicate Resolution
// ─────────────────────────────────────────────────────────────────────────────

export const listBrokerRelinkCandidates = async (): Promise<PendingBrokerRelink[]> => {
  try {
    return await listBrokerRelinkCandidatesAdapter();
  } catch (error) {
    logger.error("Error listing broker relink candidates.");
    throw error;
  }
};

export const previewBrokerRelink = async (
  request: PreviewBrokerRelinkRequest,
): Promise<BrokerRelinkPreview> => {
  try {
    return await previewBrokerRelinkAdapter(request);
  } catch (error) {
    logger.error("Error previewing broker relink.");
    throw error;
  }
};

export const resolveBrokerRelink = async (
  request: ResolveBrokerRelinkRequest,
): Promise<ResolveBrokerRelinkResponse> => {
  try {
    return await resolveBrokerRelinkAdapter(request);
  } catch (error) {
    logger.error("Error resolving broker relink.");
    throw error;
  }
};

export const resolveAmbiguousRelinkActivity = async (
  request: ResolveAmbiguousRelinkActivityRequest,
): Promise<Activity> => {
  try {
    return await resolveAmbiguousRelinkActivityAdapter(request);
  } catch (error) {
    logger.error("Error resolving ambiguous relink activity.");
    throw error;
  }
};
