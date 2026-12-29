// Sync Service
// Core service for device sync, E2EE, and pairing operations
// Uses state machine model: FRESH → REGISTERED → READY (+ STALE, RECOVERY)
//
// NOTE: State detection and enable sync are now handled by the Rust backend
// (DeviceEnrollService). This service wraps those commands and handles
// pairing operations which require real-time UI interaction.
// ===========================================================================

import {
  cancelPairingSession as cancelPairingSessionApi,
  claimPairingSession as claimPairingSessionApi,
  clearDeviceSyncData as clearDeviceSyncDataApi,
  completePairingWithTransfer as completePairingWithTransferApi,
  deleteDevice as deleteDeviceApi,
  deviceSyncGenerateSnapshotNow as deviceSyncGenerateSnapshotNowApi,
  deviceSyncStartBackgroundEngine as deviceSyncStartBackgroundEngineApi,
  deviceSyncStopBackgroundEngine as deviceSyncStopBackgroundEngineApi,
  enableDeviceSync as enableDeviceSyncApi,
  getDevice as getDeviceApi,
  getDeviceSyncIdentityStatus as getDeviceSyncIdentityStatusApi,
  getDeviceSyncReport as getDeviceSyncReportApi,
  getDeviceSyncState as getDeviceSyncStateApi,
  getPairingSourceStatus as getPairingSourceStatusApi,
  getSyncEngineStatus as getSyncEngineStatusApi,
  listDevices as listDevicesApi,
  logger,
  pollPairingKeys as pollPairingKeysApi,
  pollPairingSession as pollPairingSessionApi,
  reinitializeDeviceSync as reinitializeDeviceSyncApi,
  resetDeviceTrustDestructive as resetDeviceTrustDestructiveApi,
  resetDeviceTrustRecoverable as resetDeviceTrustRecoverableApi,
  resetPortfolioSyncData as resetPortfolioSyncDataApi,
  resetTeamSync as resetTeamSyncApi,
  dismissDeviceSyncUnresolved as dismissDeviceSyncUnresolvedApi,
  retryDeviceSyncUnresolved as retryDeviceSyncUnresolvedApi,
  revokeDevice as revokeDeviceApi,
  setDevicePortfolioSyncEnabled as setDevicePortfolioSyncEnabledApi,
  setDeviceSyncPaused as setDeviceSyncPausedApi,
  startPairingSession as startPairingSessionApi,
  syncTriggerCycle as syncTriggerCycleApi,
  updateDevice as updateDeviceApi,
} from "@/adapters";
import type {
  BackendSyncDiagnosticReport,
  BackendSyncEngineStatusResult,
  BackendSyncUnresolvedActionResult,
} from "@/adapters/types";
import type {
  DestructiveTrustResetRequest,
  DeviceTrustResetResponse,
} from "@/features/wealthfolio-connect/types";
import type {
  ClaimerSession,
  Device,
  DeviceSyncState,
  PairingStatus,
  PairingSession,
  ResetPortfolioSyncResponse,
  StateDetectionResult,
  SyncIdentity,
  TrustedDeviceSummary,
} from "../types";
import { SyncError, SyncErrorCodes, SyncStates } from "../types";

// ─────────────────────────────────────────────────────────────────────────────
// Exported Types
// ─────────────────────────────────────────────────────────────────────────────

/** Result from enabling device sync. */
export interface EnableSyncResult {
  deviceId: string;
  state: DeviceSyncState;
  keyVersion: number | null;
  serverKeyVersion: number | null;
  needsPairing: boolean;
  trustedDevices: TrustedDeviceSummary[];
}

// ─────────────────────────────────────────────────────────────────────────────
// Sync Service Class
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Sync Service
 * Manages device registration, E2EE key initialization, and pairing operations.
 * Uses state machine model for clear state transitions.
 *
 * NOTE: Core state detection and enable sync are now handled by Rust backend
 * (DeviceEnrollService). This service wraps those commands and handles
 * pairing operations which require real-time UI interaction.
 */
class SyncService {
  // ═══════════════════════════════════════════════════════════════════════════
  // STATE DETECTION (delegates to backend)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Detect the current sync state.
   * Delegates to Rust backend which handles keyring access and server verification.
   *
   * State Machine:
   * - FRESH: No deviceNonce in keychain (never enrolled on this physical device)
   * - REGISTERED: Have deviceNonce + deviceId, but no E2EE credentials
   * - READY: Fully operational - have all credentials and device is trusted
   * - STALE: Have local E2EE credentials but server key version is higher
   * - RECOVERY: Device ID exists locally but not found/revoked on server
   */
  async detectState(): Promise<StateDetectionResult> {
    logger.info("[SyncService] Detecting sync state...");

    try {
      const result = await getDeviceSyncStateApi();

      // Build device object if we have device info
      const device: Device | null =
        result.deviceId && result.deviceName
          ? {
              id: result.deviceId,
              userId: "",
              displayName: result.deviceName,
              platform: "macos",
              devicePublicKey: null,
              trustState: result.isTrusted ? "trusted" : "untrusted",
              trustedKeyVersion: result.serverKeyVersion ?? null,
              osVersion: null,
              appVersion: null,
              lastSeenAt: null,
              createdAt: new Date().toISOString(),
              isCurrent: true,
            }
          : null;

      // Build sanitized identity status from backend result (no secret fields)
      const identity: SyncIdentity | null = result.deviceId
        ? {
            deviceId: result.deviceId,
            hasRootKey: result.state === SyncStates.READY,
            keyVersion: result.keyVersion ?? undefined,
          }
        : null;

      logger.info(`[SyncService] State: ${result.state}`);
      return {
        state: result.state,
        identity,
        device,
        serverKeyVersion: result.serverKeyVersion,
        trustedDevices: result.trustedDevices,
      };
    } catch (err) {
      logger.error(`[SyncService] Failed to detect state: ${err}`);
      throw SyncError.from(err);
    }
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // ENABLE SYNC (FRESH → REGISTERED or READY)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Enable device sync by enrolling this device.
   * Delegates to Rust backend which handles:
   * - Device nonce generation
   * - Server enrollment
   * - E2EE key initialization (for BOOTSTRAP mode)
   * - Keyring storage
   *
   * Returns the result indicating if pairing is needed.
   */
  async enableSync(options?: { portfolioSyncEnabled?: boolean }): Promise<EnableSyncResult> {
    logger.info("[SyncService] Enabling sync...");

    try {
      const result = await enableDeviceSyncApi(options);
      logger.info(
        `[SyncService] Sync enabled: deviceId=${result.deviceId}, state=${result.state}, needsPairing=${result.needsPairing}`,
      );
      return result;
    } catch (err) {
      logger.error(`[SyncService] Enable sync failed: ${err}`);
      throw SyncError.from(err, SyncErrorCodes.INIT_FAILED);
    }
  }

  async getEngineStatus(): Promise<BackendSyncEngineStatusResult> {
    return getSyncEngineStatusApi();
  }

  async setPaused(paused: boolean): Promise<BackendSyncEngineStatusResult> {
    return setDeviceSyncPausedApi(paused);
  }

  async setPortfolioSyncEnabled(enabled: boolean): Promise<BackendSyncEngineStatusResult> {
    return setDevicePortfolioSyncEnabledApi(enabled);
  }

  async retryUnresolved(): Promise<BackendSyncUnresolvedActionResult> {
    return retryDeviceSyncUnresolvedApi();
  }

  async dismissUnresolved(): Promise<number> {
    return dismissDeviceSyncUnresolvedApi();
  }

  async getDiagnosticReport(): Promise<BackendSyncDiagnosticReport> {
    return getDeviceSyncReportApi();
  }

  async getPairingSourceStatus(): Promise<{
    status: "ready" | "restore_required";
    message: string;
    localCursor: number;
    serverCursor: number;
  }> {
    return getPairingSourceStatusApi();
  }

  async triggerSyncCycle(): Promise<{
    status: string;
    lockVersion: number;
    pushedCount: number;
    pulledCount: number;
    cursor: number;
    needsBootstrap: boolean;
    deadLetterCount: number;
  }> {
    const result = await syncTriggerCycleApi();
    if (result.deadLetterCount > 0) {
      logger.warn(
        `[SyncService] ${result.deadLetterCount} outbox event(s) dead-lettered (key version mismatch)`,
      );
    }
    return result;
  }

  async startBackgroundEngine(): Promise<{ status: string; message: string }> {
    return deviceSyncStartBackgroundEngineApi();
  }

  async stopBackgroundEngine(): Promise<{ status: string; message: string }> {
    return deviceSyncStopBackgroundEngineApi();
  }

  async generateSnapshotNow(): Promise<{
    status: string;
    snapshotId: string | null;
    oplogSeq: number | null;
    message: string;
  }> {
    return deviceSyncGenerateSnapshotNowApi();
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // PAIRING: ISSUER (Trusted Device — All Secrets & Crypto Stay in Rust)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Create a new pairing session (trusted device side).
   */
  async createPairingSession(): Promise<PairingSession> {
    try {
      const result = await startPairingSessionApi();
      return {
        handleId: result.handleId,
        pairingId: result.pairingId,
        code: result.code,
        keyVersion: result.keyVersion,
        expiresAt: new Date(result.expiresAt),
        status: "open",
        requireSas: result.requireSas,
      };
    } catch (err) {
      logger.error(`[SyncService] Failed to create pairing session: ${err}`);
      throw SyncError.from(err);
    }
  }

  /**
   * Poll for claimer connection (issuer side).
   */
  async pollForClaimerConnection(handleId: string): Promise<{
    claimed: boolean;
    claimerDeviceId?: string;
    sas?: string;
    status: PairingStatus;
  }> {
    const result = await pollPairingSessionApi(handleId);

    if (result.status === "cancelled") {
      throw new SyncError(SyncErrorCodes.PAIRING_ENDED, "Pairing was cancelled", false);
    }

    return {
      claimed: result.claimed,
      claimerDeviceId: result.claimerDeviceId ?? undefined,
      sas: result.sas ?? undefined,
      status: result.status,
    };
  }

  async getPairingStatus(handleId: string): Promise<PairingStatus> {
    const result = await pollPairingSessionApi(handleId);
    return result.status;
  }

  /**
   * Complete pairing with transfer — issuer side, single backend call.
   * Rust handles ECDH, SAS proof, key-bundle encryption, HMAC, and snapshot transfer.
   */
  async completePairingWithTransfer(
    handleId: string,
  ): Promise<{ remoteSeedPresent: boolean | null }> {
    try {
      await completePairingWithTransferApi(handleId);
      return { remoteSeedPresent: null };
    } catch (err) {
      throw SyncError.from(err, SyncErrorCodes.SNAPSHOT_FAILED);
    }
  }

  /**
   * Cancel a pairing session by opaque handle.
   */
  async cancelPairing(handleId: string): Promise<void> {
    await cancelPairingSessionApi(handleId);
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // PAIRING: CLAIMER (New Device — All Secrets & Crypto Stay in Rust)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Claim a pairing session using a code (claimer side).
   */
  async claimPairingSession(code: string): Promise<ClaimerSession> {
    try {
      const result = await claimPairingSessionApi(code);
      return {
        handleId: result.handleId,
        pairingId: result.pairingId,
        sas: result.sas,
        e2eeKeyVersion: result.e2eeKeyVersion,
        requireSas: result.requireSas,
        expiresAt: new Date(result.expiresAt),
        status: "claimed",
      };
    } catch (err) {
      logger.error(`[SyncService] Failed to claim pairing session: ${err}`);
      throw SyncError.from(err);
    }
  }

  /**
   * Poll for key bundle from issuer (claimer side).
   * Key decryption and validation happen strictly inside Rust.
   */
  async pollForKeyBundle(handleId: string): Promise<{
    received: boolean;
    keyVersion?: number;
    status: PairingStatus;
  }> {
    const result = await pollPairingKeysApi(handleId);

    if (result.status === "cancelled") {
      throw new SyncError(SyncErrorCodes.PAIRING_ENDED, "Pairing was cancelled", false);
    }

    if (result.status === "expired") {
      throw new SyncError(SyncErrorCodes.PAIRING_EXPIRED, "Pairing session expired", false);
    }

    return {
      received: result.received,
      keyVersion: result.keyVersion ?? undefined,
      status: result.status,
    };
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // DEVICE MANAGEMENT
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Get the current device info from the server.
   */
  async getCurrentDevice(): Promise<Device | null> {
    let deviceId: string | null = null;
    try {
      const status = await getDeviceSyncIdentityStatusApi();
      deviceId = status.deviceId;
    } catch {
      return null;
    }
    if (!deviceId) return null;

    try {
      const device = await getDeviceApi(deviceId);
      return { ...device, isCurrent: true };
    } catch (err) {
      if (SyncError.needsRecovery(err)) {
        return null;
      }
      throw SyncError.from(err);
    }
  }

  /**
   * Get all devices for the user.
   */
  async listDevices(scope?: "my" | "team"): Promise<Device[]> {
    let currentDeviceId: string | null = null;
    try {
      const status = await getDeviceSyncIdentityStatusApi();
      currentDeviceId = status.deviceId;
    } catch {
      // Preserve read-only device listing when local credential storage is temporarily unavailable.
    }
    const devices = await listDevicesApi(scope);
    return devices.map((d) => ({
      ...d,
      isCurrent: d.id === currentDeviceId,
    }));
  }

  /**
   * Rename a device.
   */
  async renameDevice(deviceId: string, name: string): Promise<void> {
    await updateDeviceApi(deviceId, name);
  }

  /**
   * Revoke a device's trust.
   */
  async revokeDevice(deviceId: string): Promise<void> {
    await revokeDeviceApi(deviceId);
  }

  /**
   * Delete a device.
   */
  async deleteDevice(deviceId: string): Promise<void> {
    await deleteDeviceApi(deviceId);
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // RECOVERY (RECOVERY → FRESH)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Handle recovery by clearing local state and returning to FRESH.
   * Called when user acknowledges that their device was removed.
   */
  async handleRecovery(): Promise<void> {
    logger.info("[SyncService] Handling recovery - clearing local state");
    await clearDeviceSyncDataApi();
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // SYNC RESET (Owner only)
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Reset team sync - revokes all devices and clears local sync state in Rust.
   */
  async resetSync(reason?: string): Promise<{ keyVersion: number }> {
    const result = await resetTeamSyncApi(reason);
    return { keyVersion: result.keyVersion };
  }

  /**
   * Recoverable trust reset from a trusted device: rotates root & signing identity
   * while keeping Vault v2 brokerage connections intact (no brokerage reconnect needed).
   */
  async resetTrustRecoverable(reason?: string): Promise<DeviceTrustResetResponse> {
    return resetDeviceTrustRecoverableApi(reason);
  }

  /**
   * Destructive trust reset when no trusted device remains: confirms vault identity,
   * disconnects remote brokerage credentials, and resets device trust.
   */
  async resetTrustDestructive(
    request: DestructiveTrustResetRequest,
  ): Promise<DeviceTrustResetResponse> {
    return resetDeviceTrustDestructiveApi(request);
  }

  /**
   * Reset synced portfolio stream data while preserving device trust, signing keys,
   * personal root key, and cloud backup envelopes.
   */
  async resetPortfolioSync(): Promise<ResetPortfolioSyncResponse> {
    return resetPortfolioSyncDataApi();
  }

  /**
   * Clear all sync data (sign out).
   * Delegates to backend to clear keyring.
   */
  async clearSyncData(): Promise<void> {
    await clearDeviceSyncDataApi();
  }

  /**
   * Reinitialize sync - resets server data and enables sync in one operation.
   * Used when sync is in orphaned state (keys exist but no devices).
   */
  async reinitializeSync(): Promise<EnableSyncResult> {
    logger.info("[SyncService] Reinitializing sync...");
    const result = await reinitializeDeviceSyncApi();
    logger.info(`[SyncService] Sync reinitialized: state=${result.state}`);
    return result;
  }

  // ═══════════════════════════════════════════════════════════════════════════
}

// Export singleton instance with explicit device-sync naming.
export const deviceSyncService = new SyncService();
// Backward-compatible alias.
export const syncService = deviceSyncService;
