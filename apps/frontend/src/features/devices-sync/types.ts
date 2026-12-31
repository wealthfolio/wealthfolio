import {
  backendError,
  DEVICE_LIMIT_EXCEEDED,
  DEVICE_SIGNATURE_EXPIRED,
  PAIRING_INVALID_CODE,
  PAIRING_SESSION_EXPIRED,
  PAIRING_SIGNATURE_INVALID,
  PAIRING_SIGNING_KEY_REQUIRED,
  PAIRING_UPDATE_REQUIRED,
  RECENT_AUTH_REQUIRED,
  SIGNING_KEY_ALREADY_BOUND,
  SIGNING_KEY_INVALID,
  SYNC_IDENTITY_CHANGED,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_INVALID,
} from "@/lib/backend-error";

// Device Sync Types
// =================
// Types matching the new REST API for device sync

export type TrustState = "trusted" | "untrusted" | "revoked";
export type DevicePlatform =
  | "ios"
  | "android"
  | "mac"
  | "macos"
  | "windows"
  | "linux"
  | "web"
  | "server";
export type PairingRole = "issuer" | "claimer";
export type PairingStatus = "open" | "claimed" | "approved" | "completed" | "cancelled" | "expired";
export type EnrollmentMode = "BOOTSTRAP" | "PAIR" | "READY";
// ─────────────────────────────────────────────────────────────────────────────
// Device Sync State Machine
// ─────────────────────────────────────────────────────────────────────────────

/**
 * Device sync state machine constants.
 *
 * States:
 * - FRESH: No deviceNonce in keychain (never enrolled on this physical device)
 * - REGISTERED: Have deviceNonce + deviceId, but no E2EE credentials (rootKey/keyVersion)
 * - READY: Fully operational - have deviceNonce + deviceId + rootKey + keyVersion
 * - STALE: Have local E2EE credentials but server key version is higher (need re-pair)
 * - RECOVERY: Device ID not found on server (was revoked/deleted from another device)
 * - ORPHANED: Keys exist on server but no trusted devices to pair with (need reset)
 */
export const SyncStates = {
  FRESH: "FRESH",
  REGISTERED: "REGISTERED",
  READY: "READY",
  STALE: "STALE",
  RECOVERY: "RECOVERY",
  ORPHANED: "ORPHANED",
} as const;

export type DeviceSyncState = (typeof SyncStates)[keyof typeof SyncStates];

/**
 * Sanitized sync identity status safe to expose to the frontend.
 * Secret material (deviceNonce, rootKey, deviceSecretKey) stays strictly in Rust.
 */
export interface SyncIdentity {
  /** Server-assigned device ID */
  deviceId?: string;
  /** Whether an E2EE root key is present in the backend secret store */
  hasRootKey?: boolean;
  /** E2EE key version (epoch) */
  keyVersion?: number;
}

/** Sanitized response from `device_sync_identity_status`. */
export interface SyncIdentityStatus {
  deviceId: string | null;
  hasRootKey: boolean;
  keyVersion: number | null;
}

/**
 * Result of detecting the current sync state.
 */
export interface StateDetectionResult {
  /** Current state */
  state: DeviceSyncState;
  /** Identity from keychain (if any) */
  identity: SyncIdentity | null;
  /** Device info from server (if fetched) */
  device: Device | null;
  /** Server's E2EE key version (if known) */
  serverKeyVersion: number | null;
  /** Trusted devices for pairing (in REGISTERED state) */
  trustedDevices: TrustedDeviceSummary[];
}

// ─────────────────────────────────────────────────────────────────────────────
// Device Types
// ─────────────────────────────────────────────────────────────────────────────

// Device information from the API
export interface Device {
  id: string;
  userId: string;
  displayName: string;
  platform: DevicePlatform;
  devicePublicKey: string | null;
  signingPublicKey?: string | null;
  trustState: TrustState;
  trustedKeyVersion: number | null;
  osVersion: string | null;
  appVersion: string | null;
  position?: number | null;
  changesUpTo?: string | null;
  lastSeenAt: string | null;
  createdAt: string;
  // Client-side flag
  isCurrent?: boolean;
}

// Summary of a trusted device (used in PAIR mode response)
export interface TrustedDeviceSummary {
  id: string;
  name: string;
  platform: string;
  lastSeenAt: string | null;
}

// Response from resetting team sync (destructive full trust + data reset)
export interface ResetTeamSyncResponse {
  success: boolean;
  keyVersion: number;
  resetAt: string | null;
}

// Response from resetting synced portfolio stream data while preserving device trust
export interface ResetPortfolioSyncResponse {
  success: boolean;
  portfolioGeneration: number;
  e2eeKeyVersion: number;
}

// Response from binding an Ed25519 signing key to a trusted legacy device
export interface BindSigningKeyResponse {
  success: boolean;
  alreadyBound: boolean;
  keyVersion: number;
}

// ─────────────────────────────────────────────────────────────────────────────
// Pairing Types (Sanitized — All Secrets Stay in Rust)
// ─────────────────────────────────────────────────────────────────────────────

// Generic success response
export interface SuccessResponse {
  success: boolean;
}

// Response from starting an issuer pairing session in Rust
export interface StartedPairingSession {
  handleId: string;
  pairingId: string;
  code: string;
  keyVersion: number;
  expiresAt: string;
  requireSas: boolean;
}

// Response from polling an issuer pairing session in Rust
export interface PolledPairingSession {
  status: PairingStatus;
  claimed: boolean;
  claimerDeviceId: string | null;
  sas: string | null;
}

// Response from claiming a pairing session in Rust
export interface ClaimedPairingSession {
  handleId: string;
  pairingId: string;
  sas: string;
  e2eeKeyVersion: number;
  requireSas: boolean;
  expiresAt: string;
}

// Response from polling claimer keys in Rust
export interface PolledPairingKeys {
  received: boolean;
  status: PairingStatus;
  keyVersion: number | null;
}

// ─────────────────────────────────────────────────────────────────────────────
// Pairing Session State (Client-side — Opaque Handles Only)
// ─────────────────────────────────────────────────────────────────────────────

// Pairing session (issuer side)
export interface PairingSession {
  handleId: string;
  pairingId: string;
  code: string;
  claimerDeviceId?: string;
  sas?: string;
  keyVersion: number;
  expiresAt: Date;
  status: PairingStatus;
  requireSas: boolean;
}

// Claimer session state (for new device being paired)
export interface ClaimerSession {
  handleId: string;
  pairingId: string;
  sas: string;
  e2eeKeyVersion: number;
  requireSas: boolean;
  expiresAt: Date;
  status: PairingStatus;
}

// ─────────────────────────────────────────────────────────────────────────────
// Error Handling
// ─────────────────────────────────────────────────────────────────────────────

// Known error codes
export const SyncErrorCodes = {
  // State-related errors
  DEVICE_NOT_FOUND: "DEVICE_NOT_FOUND",
  DEVICE_REVOKED: "DEVICE_REVOKED",
  NO_DEVICE: "NO_DEVICE",
  NO_ACCESS_TOKEN: "NO_ACCESS_TOKEN",

  // Key-related errors
  KEYS_INIT_FAILED: "KEYS_INIT_FAILED",
  ROOT_KEY_NOT_FOUND: "ROOT_KEY_NOT_FOUND",
  KEYS_ALREADY_INITIALIZED: "KEYS_ALREADY_INITIALIZED",
  KEY_VERSION_MISMATCH: "KEY_VERSION_MISMATCH",
  LAST_TRUSTED_DEVICE: "LAST_TRUSTED_DEVICE",

  // Pairing errors
  REQUIRES_PAIRING: "REQUIRES_PAIRING",
  NO_SESSION: "NO_SESSION",
  NO_CLAIM: "NO_CLAIM",
  INVALID_SESSION: "INVALID_SESSION",
  PAIRING_ENDED: "PAIRING_ENDED",
  PAIRING_EXPIRED: "PAIRING_EXPIRED",
  CLAIMER_NOT_FOUND: "CLAIMER_NOT_FOUND",
  SNAPSHOT_FAILED: "SNAPSHOT_FAILED",
  SOURCE_RESTORE_REQUIRED: "SOURCE_RESTORE_REQUIRED",

  // General errors
  INIT_FAILED: "INIT_FAILED",
  NETWORK_ERROR: "NETWORK_ERROR",
  UNKNOWN_ERROR: "UNKNOWN_ERROR",
} as const;

// Custom error class for sync operations
export class SyncError extends Error {
  constructor(
    public code: string,
    message: string,
    public recoverable = true,
  ) {
    super(message);
    this.name = "SyncError";
  }

  /**
   * Create a SyncError from an unknown error.
   */
  static from(error: unknown, defaultCode: string = SyncErrorCodes.UNKNOWN_ERROR): SyncError {
    if (error instanceof SyncError) return error;

    const normalizedBackend = backendError(error);
    if (normalizedBackend) {
      if (
        normalizedBackend.errorCode === PAIRING_INVALID_CODE ||
        normalizedBackend.errorCode === DEVICE_SIGNATURE_EXPIRED ||
        normalizedBackend.errorCode === RECENT_AUTH_REQUIRED
      ) {
        return new SyncError(normalizedBackend.errorCode, normalizedBackend.message, true);
      }
      if (
        normalizedBackend.errorCode === PAIRING_SESSION_EXPIRED ||
        normalizedBackend.errorCode === SYNC_PAIRING_SESSION_INVALID ||
        normalizedBackend.errorCode === SYNC_PAIRING_SESSION_EXPIRED ||
        normalizedBackend.errorCode === SYNC_IDENTITY_CHANGED ||
        normalizedBackend.errorCode === SIGNING_KEY_ALREADY_BOUND ||
        normalizedBackend.errorCode === SIGNING_KEY_INVALID ||
        normalizedBackend.errorCode === PAIRING_SIGNATURE_INVALID ||
        normalizedBackend.errorCode === PAIRING_UPDATE_REQUIRED ||
        normalizedBackend.errorCode === PAIRING_SIGNING_KEY_REQUIRED ||
        normalizedBackend.errorCode === DEVICE_LIMIT_EXCEEDED
      ) {
        return new SyncError(normalizedBackend.errorCode, normalizedBackend.message, false);
      }
    }

    const message = error instanceof Error ? error.message : String(error);

    // Profile/subscription denials are domain decisions, including when the
    // HTTP status also resembles a generic pairing conflict or auth failure.
    const domainCode =
      /\b(SUBSCRIPTION_[A-Z_]+|PLAN_UPGRADE_REQUIRED|DEVICE_LIMIT_EXCEEDED|BACKUP_SUBSCRIPTION_REQUIRED|BACKUP_READ_GRACE_EXPIRED)\b/.exec(
        message,
      )?.[1];
    if (domainCode) return new SyncError(domainCode, message, false);

    // Try to detect specific error types
    if (SyncError.isDeviceNotFound(error)) {
      return new SyncError(SyncErrorCodes.DEVICE_NOT_FOUND, message, true);
    }
    if (SyncError.isDeviceRevoked(error)) {
      return new SyncError(SyncErrorCodes.DEVICE_REVOKED, message, true);
    }
    if (SyncError.isNoAccessToken(error)) {
      return new SyncError(SyncErrorCodes.NO_ACCESS_TOKEN, message, true);
    }
    if (SyncError.isLastTrustedDevice(error)) {
      return new SyncError(SyncErrorCodes.LAST_TRUSTED_DEVICE, message, false);
    }
    if (SyncError.isKeysAlreadyInitialized(error)) {
      return new SyncError(SyncErrorCodes.KEYS_ALREADY_INITIALIZED, message, true);
    }
    if (SyncError.isSourceRestoreRequired(error)) {
      return new SyncError(SyncErrorCodes.SOURCE_RESTORE_REQUIRED, message, false);
    }

    return new SyncError(defaultCode, message, true);
  }

  static isDeviceNotFound(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.DEVICE_NOT_FOUND;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return (
        msg.includes("device not found") ||
        msg.includes("device_not_found") ||
        msg.includes("device was unpaired") ||
        msg.includes('"code":"not_found"') ||
        msg.includes('"code":"device_not_found"') ||
        (msg.includes("404") && msg.includes("device"))
      );
    }
    return false;
  }

  static isDeviceRevoked(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.DEVICE_REVOKED;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return (
        msg.includes("device revoked") ||
        msg.includes("device_revoked") ||
        msg.includes("trust revoked") ||
        msg.includes('"trustState":"revoked"')
      );
    }
    return false;
  }

  static isNoAccessToken(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.NO_ACCESS_TOKEN;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return (
        msg.includes("no access token") ||
        msg.includes("please sign in") ||
        msg.includes("401") ||
        msg.includes("unauthorized")
      );
    }
    return false;
  }

  static isLastTrustedDevice(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.LAST_TRUSTED_DEVICE;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return msg.includes("last_trusted_device") || msg.includes("last trusted device");
    }
    return false;
  }

  static isKeysAlreadyInitialized(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.KEYS_ALREADY_INITIALIZED;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return (
        msg.includes("keys already initialized") || msg.includes("409") || msg.includes("conflict")
      );
    }
    return false;
  }

  static isSourceRestoreRequired(error: unknown): boolean {
    if (error instanceof SyncError) {
      return error.code === SyncErrorCodes.SOURCE_RESTORE_REQUIRED;
    }
    if (error instanceof Error) {
      const msg = error.message.toLowerCase();
      return (
        msg.includes("sync_source_restore_required") ||
        (msg.includes("restore sync") && msg.includes("connect another device"))
      );
    }
    return false;
  }

  /**
   * Check if this error indicates the device needs recovery.
   * This happens when the device ID exists locally but not on the server.
   */
  static needsRecovery(error: unknown): boolean {
    return SyncError.isDeviceNotFound(error) || SyncError.isDeviceRevoked(error);
  }

  static needsSourceRestore(error: unknown): boolean {
    return SyncError.isSourceRestoreRequired(error);
  }
}
