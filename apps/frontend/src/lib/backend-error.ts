import i18n, { type TFunction } from "i18next";
import { LOAN_ERROR_KEYS } from "./loan-error-codes";

export const CONNECT_REBIND_REQUIRED = "CONNECT_REBIND_REQUIRED";
export const BACKUP_REAUTHENTICATION_REQUIRED = "BACKUP_REAUTHENTICATION_REQUIRED";
export const BACKUP_MANUAL_LIMIT = "BACKUP_MANUAL_LIMIT";
export const SYNC_PAIRING_SESSION_INVALID = "SYNC_PAIRING_SESSION_INVALID";
export const SYNC_PAIRING_SESSION_EXPIRED = "SYNC_PAIRING_SESSION_EXPIRED";
export const PAIRING_INVALID_CODE = "PAIRING_INVALID_CODE";
export const PAIRING_SESSION_EXPIRED = "PAIRING_SESSION_EXPIRED";
export const SYNC_IDENTITY_CHANGED = "SYNC_IDENTITY_CHANGED";
export const RECENT_AUTH_REQUIRED = "RECENT_AUTH_REQUIRED";
export const SIGNING_KEY_ALREADY_BOUND = "SIGNING_KEY_ALREADY_BOUND";
export const SIGNING_KEY_INVALID = "SIGNING_KEY_INVALID";
export const DEVICE_SIGNATURE_EXPIRED = "DEVICE_SIGNATURE_EXPIRED";
export const PAIRING_SIGNATURE_INVALID = "PAIRING_SIGNATURE_INVALID";
export const PAIRING_UPDATE_REQUIRED = "PAIRING_UPDATE_REQUIRED";
export const PAIRING_SIGNING_KEY_REQUIRED = "PAIRING_SIGNING_KEY_REQUIRED";
export const BROKER_VAULT_V2_REQUIRED = "BROKER_VAULT_V2_REQUIRED";
export const BROKER_VAULT_V2_DISABLED = "BROKER_VAULT_V2_DISABLED";
export const BROKER_VAULT_RESET_REQUIRED = "BROKER_VAULT_RESET_REQUIRED";
export const BROKER_VAULT_RECOVERY_REQUIRED = "BROKER_VAULT_RECOVERY_REQUIRED";
export const BROKER_DELETION_PENDING = "BROKER_DELETION_PENDING";
export const BROKER_DELETION_FAILED = "BROKER_DELETION_FAILED";
export const ROOT_EPOCH_MISMATCH = "ROOT_EPOCH_MISMATCH";
export const DEVICE_LIMIT_EXCEEDED = "DEVICE_LIMIT_EXCEEDED";
export const DEVICE_REVOKED = "DEVICE_REVOKED";
export const DEVICE_NOT_TRUSTED = "DEVICE_NOT_TRUSTED";
export const DEVICE_SIGNATURE_REQUIRED = "DEVICE_SIGNATURE_REQUIRED";
export const VAULT_CONFLICT = "VAULT_CONFLICT";
export const IDEMPOTENCY_KEY_CONFLICT = "IDEMPOTENCY_KEY_CONFLICT";
export const BROKER_RELINK_START_DATE_NOT_READY = "BROKER_RELINK_START_DATE_NOT_READY";
export const HOUSEHOLD_SHARING_DISABLED = "HOUSEHOLD_SHARING_DISABLED";
export const HOUSEHOLD_SHARING_PLAN_REQUIRED = "HOUSEHOLD_SHARING_PLAN_REQUIRED";
export const HOUSEHOLD_SHARE_NOT_FOUND = "HOUSEHOLD_SHARE_NOT_FOUND";
export const HOUSEHOLD_SHARE_NOT_ACTIVE = "HOUSEHOLD_SHARE_NOT_ACTIVE";
export const HOUSEHOLD_SHARE_ALREADY_EXISTS = "HOUSEHOLD_SHARE_ALREADY_EXISTS";
export const HOUSEHOLD_SHARE_REVISION_CONFLICT = "HOUSEHOLD_SHARE_REVISION_CONFLICT";
export const HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE = "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE";
export const HOUSEHOLD_SHARE_DIGEST_MISMATCH = "HOUSEHOLD_SHARE_DIGEST_MISMATCH";
export const HOUSEHOLD_PAIRING_EXPIRED = "HOUSEHOLD_PAIRING_EXPIRED";
export const HOUSEHOLD_PAIRING_INVALID_STATE = "HOUSEHOLD_PAIRING_INVALID_STATE";
export const HOUSEHOLD_PAIRING_MAX_ATTEMPTS = "HOUSEHOLD_PAIRING_MAX_ATTEMPTS";
export const ACCOUNT_PERFORMANCE_PENDING = "ACCOUNT_PERFORMANCE_PENDING";

// Backend identifiers are an API contract; translation keys belong to the UI.
const ERROR_KEYS: Record<string, string> = {
  internal_error: "common:backendErrors.internal",
  [ACCOUNT_PERFORMANCE_PENDING]: "common:globalEvents.calculatingPortfolioPerformance",
  invalid_input: "common:backendErrors.invalidInput",
  conflict: "common:backendErrors.conflict",
  not_found: "common:backendErrors.notFound",
  unauthorized: "common:backendErrors.unauthorized",
  forbidden: "common:backendErrors.forbidden",
  not_implemented: "common:backendErrors.unavailable",
  provider_key_missing: "common:backendErrors.providerKeyMissing",
  provider_unknown: "common:backendErrors.providerUnknown",
  provider_unavailable: "common:backendErrors.providerUnavailable",
  SECRET_TOO_LARGE: "common:backendErrors.secretTooLarge",
  SECRET_STORE_UNAVAILABLE: "common:backendErrors.secretStoreUnavailable",
  INVALID_SNAPSHOT_DATE: "account:snapshot.invalid_date_update_desc",
  ASSET_IDENTITY_CONFLICT: "asset:editSheet.identity_conflict",
  [CONNECT_REBIND_REQUIRED]: "common:profiles.errors.rebind",
  [BACKUP_REAUTHENTICATION_REQUIRED]: "settings:cloud_backup_reauth",
  [BACKUP_MANUAL_LIMIT]: "settings:cloud_backup_manual_limit",
  PROFILE_BUSY: "common:profiles.errors.busy",
  custom_provider_code_reserved: "common:backendErrors.customProviderCodeReserved",
  custom_provider_in_use: "common:backendErrors.customProviderInUse",
  ADDON_MANIFEST_MISSING: "common:backendErrors.addonManifestMissing",
  ADDON_MAIN_FILE_MISSING: "common:backendErrors.addonMainFileMissing",
  ADDON_NEEDS_NEWER_VERSION: "common:backendErrors.addonNeedsNewerVersion",
  ADDON_HOST_NOT_APPROVED: "common:backendErrors.addonHostNotApproved",
  QUOTE_CURRENCY_REQUIRED: "common:backendErrors.quoteCurrencyRequired",
  DUPLICATE_ACTIVITY: "common:backendErrors.duplicateActivity",
  ALTERNATIVE_ASSET_NOT_IN_ACCOUNT: "common:backendErrors.alternativeAssetNotInAccount",
  RETIREMENT_PROJECTION_CHANGED: "goals:risk_lab.errors.projection_changed",
  SPREADSHEET_PASSWORD_PROTECTED: "common:backendErrors.spreadsheetPasswordProtected",
  SPREADSHEET_UNREADABLE: "common:backendErrors.spreadsheetUnreadable",
  SPREADSHEET_EMPTY: "common:backendErrors.spreadsheetEmpty",
  OFX_NOT_A_STATEMENT: "common:backendErrors.ofxNotAStatement",
  OFX_INVESTMENT_STATEMENT: "common:backendErrors.ofxInvestmentStatement",
  OFX_NO_STATEMENT: "common:backendErrors.ofxNoStatement",
  OFX_NO_TRANSACTIONS: "common:backendErrors.ofxNoTransactions",
  SUBSCRIPTION_REQUIRED: "connect:subscription.syncPausedDescription",
  PLAN_UPGRADE_REQUIRED: "connect:upgrade.title",
  RATE_LIMITED: "common:backendErrors.rateLimited",
  [SYNC_PAIRING_SESSION_INVALID]: "sync:result.connectionFailed",
  [SYNC_PAIRING_SESSION_EXPIRED]: "sync:displayCode.expiredDescription",
  [PAIRING_INVALID_CODE]: "sync:errors.invalidCode",
  [PAIRING_SESSION_EXPIRED]: "sync:errors.expired",
  [SYNC_IDENTITY_CHANGED]: "sync:stale.keysNeedUpdatingDescription",
  [RECENT_AUTH_REQUIRED]: "common:backendErrors.recentAuthRequired",
  [SIGNING_KEY_ALREADY_BOUND]: "common:backendErrors.signingKeyAlreadyBound",
  [SIGNING_KEY_INVALID]: "common:backendErrors.signingKeyInvalid",
  [DEVICE_SIGNATURE_EXPIRED]: "sync:quietStatus.clockSkewDescription",
  [PAIRING_SIGNATURE_INVALID]: "common:backendErrors.pairingSignatureInvalid",
  [PAIRING_UPDATE_REQUIRED]: "common:backendErrors.pairingUpdateRequired",
  [PAIRING_SIGNING_KEY_REQUIRED]: "common:backendErrors.pairingSigningKeyRequired",
  [BROKER_VAULT_V2_REQUIRED]: "connect:vaultErrors.vaultV2Required",
  [BROKER_VAULT_V2_DISABLED]: "connect:vaultErrors.vaultV2Disabled",
  [BROKER_VAULT_RESET_REQUIRED]: "connect:vaultErrors.vaultResetRequired",
  [BROKER_VAULT_RECOVERY_REQUIRED]: "connect:vaultErrors.vaultRecoveryRequired",
  [BROKER_DELETION_PENDING]: "connect:vaultErrors.deletionPending",
  [BROKER_DELETION_FAILED]: "connect:vaultErrors.deletionFailed",
  [ROOT_EPOCH_MISMATCH]: "connect:vaultErrors.rootEpochMismatch",
  [DEVICE_LIMIT_EXCEEDED]: "sync:errors.deviceLimitExceeded",
  [DEVICE_REVOKED]: "connect:vaultErrors.deviceRevoked",
  [DEVICE_NOT_TRUSTED]: "connect:vaultErrors.deviceNotTrusted",
  [DEVICE_SIGNATURE_REQUIRED]: "connect:vaultErrors.deviceSignatureRequired",
  [VAULT_CONFLICT]: "connect:vaultErrors.vaultConflict",
  [IDEMPOTENCY_KEY_CONFLICT]: "connect:vaultErrors.idempotencyConflict",
  [BROKER_RELINK_START_DATE_NOT_READY]: "connect:relink.startDateNotReady",
  [HOUSEHOLD_SHARING_DISABLED]: "connect:householdSharing.errors.disabled",
  [HOUSEHOLD_SHARING_PLAN_REQUIRED]: "connect:householdSharing.errors.planRequired",
  [HOUSEHOLD_SHARE_NOT_FOUND]: "connect:householdSharing.errors.notFound",
  [HOUSEHOLD_SHARE_NOT_ACTIVE]: "connect:householdSharing.errors.notActive",
  [HOUSEHOLD_SHARE_ALREADY_EXISTS]: "connect:householdSharing.errors.alreadyExists",
  [HOUSEHOLD_SHARE_REVISION_CONFLICT]: "connect:householdSharing.errors.revisionConflict",
  [HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE]: "connect:householdSharing.errors.snapshotTooLarge",
  [HOUSEHOLD_SHARE_DIGEST_MISMATCH]: "connect:householdSharing.errors.digestMismatch",
  [HOUSEHOLD_PAIRING_EXPIRED]: "connect:householdSharing.errors.pairingExpired",
  [HOUSEHOLD_PAIRING_INVALID_STATE]: "connect:householdSharing.errors.pairingInvalidState",
  [HOUSEHOLD_PAIRING_MAX_ATTEMPTS]: "connect:householdSharing.errors.pairingMaxAttempts",
};

/** Retains a code, never the server's arbitrary message, cause, or parameters. */
export class BackendError extends Error {
  readonly errorCode: string;
  readonly outcomeUnknown?: boolean;

  constructor(code: string, outcomeUnknown?: boolean) {
    // Keep existing loan form handling of the closed set of stable refusals.
    super(Object.hasOwn(LOAN_ERROR_KEYS, code) ? code : "The operation could not be completed.");
    this.name = "BackendError";
    this.outcomeUnknown = outcomeUnknown;
    this.errorCode =
      Object.hasOwn(ERROR_KEYS, code) || Object.hasOwn(LOAN_ERROR_KEYS, code)
        ? code
        : "internal_error";
    // Existing views read Error.message. Resolve that compatibility property on
    // access rather than caching a translation in React Query's error state.
    Object.defineProperty(this, "message", {
      configurable: true,
      get: () =>
        Object.hasOwn(LOAN_ERROR_KEYS, this.errorCode)
          ? this.errorCode
          : i18n.isInitialized
            ? backendErrorText(this, i18n.t)
            : "The operation could not be completed.",
    });
  }

  // Views show errors with String(error); keep the class name out of that text.
  override toString(): string {
    return this.message;
  }
}

export function isAccountPerformancePending(error: unknown): boolean {
  return error instanceof BackendError && error.errorCode === ACCOUNT_PERFORMANCE_PENDING;
}

/** Normalize both HTTP error envelopes and Tauri CommandError payloads. */
export function backendError(cause: unknown): BackendError | undefined {
  if (cause instanceof BackendError) return cause;
  if (typeof cause === "string") {
    if (
      cause.split(":")[0] === "PROFILE_BUSY" ||
      cause === "Profile operations are running. Wait for them to finish and try again." ||
      cause === "Connect account change is in progress. Try again."
    ) {
      return new BackendError("PROFILE_BUSY");
    }
    // Legacy desktop commands stringify DeviceSyncError::ApiError.
    const apiCode =
      /^(?:API error \(\d{3}\): |API error \d{3}: )?(BACKUP_REAUTHENTICATION_REQUIRED|BACKUP_MANUAL_LIMIT|PAIRING_INVALID_CODE|PAIRING_SESSION_EXPIRED|RECENT_AUTH_REQUIRED|SIGNING_KEY_ALREADY_BOUND|SIGNING_KEY_INVALID|DEVICE_SIGNATURE_EXPIRED|PAIRING_SIGNATURE_INVALID|PAIRING_UPDATE_REQUIRED|PAIRING_SIGNING_KEY_REQUIRED|BROKER_VAULT_V2_REQUIRED|BROKER_VAULT_V2_DISABLED|BROKER_VAULT_RESET_REQUIRED|BROKER_VAULT_RECOVERY_REQUIRED|BROKER_DELETION_PENDING|BROKER_DELETION_FAILED|ROOT_EPOCH_MISMATCH|DEVICE_LIMIT_EXCEEDED|DEVICE_REVOKED|DEVICE_NOT_TRUSTED|DEVICE_SIGNATURE_REQUIRED|VAULT_CONFLICT|IDEMPOTENCY_KEY_CONFLICT|HOUSEHOLD_SHARING_DISABLED|HOUSEHOLD_SHARING_PLAN_REQUIRED|HOUSEHOLD_SHARE_NOT_FOUND|HOUSEHOLD_SHARE_NOT_ACTIVE|HOUSEHOLD_SHARE_ALREADY_EXISTS|HOUSEHOLD_SHARE_REVISION_CONFLICT|HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE|HOUSEHOLD_SHARE_DIGEST_MISMATCH|HOUSEHOLD_PAIRING_EXPIRED|HOUSEHOLD_PAIRING_INVALID_STATE|HOUSEHOLD_PAIRING_MAX_ATTEMPTS)(?::|$)/.exec(
        cause,
      )?.[1];
    if (apiCode) return new BackendError(apiCode);
  }
  if (typeof cause === "string") {
    const prefix = cause.split(":")[0];
    if (
      prefix === CONNECT_REBIND_REQUIRED ||
      prefix === SYNC_PAIRING_SESSION_INVALID ||
      prefix === SYNC_PAIRING_SESSION_EXPIRED ||
      prefix === SYNC_IDENTITY_CHANGED ||
      prefix === RECENT_AUTH_REQUIRED ||
      prefix === SIGNING_KEY_ALREADY_BOUND ||
      prefix === SIGNING_KEY_INVALID ||
      prefix === DEVICE_SIGNATURE_EXPIRED ||
      prefix === PAIRING_SIGNATURE_INVALID ||
      prefix === PAIRING_UPDATE_REQUIRED ||
      prefix === PAIRING_SIGNING_KEY_REQUIRED ||
      prefix === BROKER_VAULT_V2_REQUIRED ||
      prefix === BROKER_VAULT_V2_DISABLED ||
      prefix === BROKER_VAULT_RESET_REQUIRED ||
      prefix === BROKER_VAULT_RECOVERY_REQUIRED ||
      prefix === BROKER_DELETION_PENDING ||
      prefix === BROKER_DELETION_FAILED ||
      prefix === ROOT_EPOCH_MISMATCH ||
      prefix === DEVICE_LIMIT_EXCEEDED ||
      prefix === DEVICE_REVOKED ||
      prefix === DEVICE_NOT_TRUSTED ||
      prefix === DEVICE_SIGNATURE_REQUIRED ||
      prefix === VAULT_CONFLICT ||
      prefix === IDEMPOTENCY_KEY_CONFLICT
    ) {
      return new BackendError(prefix);
    }
  }
  if (
    typeof cause === "string" &&
    (Object.hasOwn(ERROR_KEYS, cause) || Object.hasOwn(LOAN_ERROR_KEYS, cause))
  )
    return new BackendError(cause);
  if (typeof cause !== "object" || cause === null) return undefined;
  if ("ServiceError" in cause) return backendError(cause.ServiceError);
  const code =
    "errorCode" in cause && typeof cause.errorCode === "string" ? cause.errorCode : undefined;
  const outcomeUnknown =
    "outcomeUnknown" in cause && typeof cause.outcomeUnknown === "boolean"
      ? cause.outcomeUnknown
      : undefined;
  if (code !== undefined || outcomeUnknown !== undefined) {
    return new BackendError(code ?? "internal_error", outcomeUnknown);
  }
  // Older desktop commands and local callers may still reject with code-only Errors.
  if (cause instanceof Error) return backendError(cause.message);
  return undefined;
}

/** Resolve at display time so changing language also changes visible errors. */
export function backendErrorText(cause: unknown, t: TFunction): string {
  const error = backendError(cause);
  const code = error?.errorCode ?? "internal_error";
  return t(ERROR_KEYS[code] ?? LOAN_ERROR_KEYS[code] ?? ERROR_KEYS.internal_error);
}
