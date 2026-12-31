import i18n from "i18next";
import { logger } from "@/adapters";
import {
  backendError,
  PAIRING_INVALID_CODE,
  PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_EXPIRED,
} from "@/lib/backend-error";
import { isMfaRequiredError } from "@/features/wealthfolio-connect/lib/mfa";
import { SyncError } from "../types";

export function rawSyncErrorMessage(error: unknown): string {
  if (!error) return "";
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  if (typeof error === "number" || typeof error === "boolean" || typeof error === "bigint") {
    return String(error);
  }
  if (typeof error === "symbol") return error.description ?? "Unknown error";

  try {
    return JSON.stringify(error);
  } catch {
    return "Unknown error";
  }
}

function portfolioRepairMessage(message: string): string | null {
  const lower = message.toLowerCase();
  if (!lower.includes("deleted account link") || !lower.includes("settings > portfolios")) {
    return null;
  }

  const portfolioName = /Portfolio "([^"]+)"/.exec(message)?.[1];
  if (portfolioName) {
    return i18n.t("sync:errors.namedPortfolioRepair", { name: portfolioName });
  }

  return i18n.t("sync:errors.portfolioRepair");
}

function isTechnicalSyncError(message: string): boolean {
  const lower = message.toLowerCase();
  return (
    lower.includes("database operation") ||
    lower.includes("internal database") ||
    lower.includes("foreign key") ||
    lower.includes("constraint") ||
    lower.includes("sqlite") ||
    lower.includes("rowid=") ||
    lower.includes("table=") ||
    lower.includes("entity=") ||
    lower.includes(" pk=") ||
    lower.includes("cannot upload snapshot") ||
    lower.includes("snapshot bootstrap failed") ||
    lower.includes("snapshot restore failed")
  );
}

/** Cloud denials that pause sync until the user acts (subscription, plan, 2FA code). */
export function cloudSubscriptionErrorMessage(error: unknown): string | null {
  // Commands answer with the reviewed code; event payloads still carry text.
  const code = backendError(error)?.errorCode;
  if (code === "SUBSCRIPTION_REQUIRED") return i18n.t("connect:subscription.syncPausedDescription");
  if (code === "PLAN_UPGRADE_REQUIRED") return i18n.t("connect:upgrade.title");
  const message = rawSyncErrorMessage(error);
  if (code === "MFA_REQUIRED" || isMfaRequiredError(message)) {
    return i18n.t("connect:mfaSyncPaused.description");
  }
  if (/\b(?:SUBSCRIPTION_[A-Z_]+|BACKUP_SUBSCRIPTION_REQUIRED)\b/.test(message)) {
    return i18n.t("connect:subscription.syncPausedDescription");
  }
  if (message.includes("PLAN_UPGRADE_REQUIRED")) return i18n.t("connect:upgrade.title");
  return null;
}

export function userFacingSyncErrorMessage(
  error: unknown,
  fallback = i18n.t("sync:errors.fallback"),
): string {
  const code = error instanceof SyncError ? error.code : backendError(error)?.errorCode;
  if (code === PAIRING_INVALID_CODE) {
    return i18n.t("sync:errors.invalidCode");
  }
  if (code === PAIRING_SESSION_EXPIRED || code === SYNC_PAIRING_SESSION_EXPIRED) {
    return i18n.t("sync:errors.expired");
  }

  const message = rawSyncErrorMessage(error).trim();
  if (!message) return fallback;

  const subscriptionMessage = cloudSubscriptionErrorMessage(message);
  if (subscriptionMessage) return subscriptionMessage;

  const lower = message.toLowerCase();
  const repairMessage = portfolioRepairMessage(message);
  if (repairMessage) return repairMessage;

  if (lower.includes("sync_source_restore_required")) {
    return i18n.t("sync:errors.restoreRequired");
  }
  if (lower.includes("invalid") && lower.includes("code")) {
    return i18n.t("sync:errors.invalidCode");
  }
  if (lower.includes("expired")) return i18n.t("sync:errors.expired");
  if (lower.includes("cancel")) return i18n.t("sync:errors.cancelled");
  if (lower.includes("network") || lower.includes("fetch")) {
    return i18n.t("sync:errors.network");
  }
  if (lower.includes("timeout")) return i18n.t("sync:errors.timeout");
  if (lower.includes("not found")) return i18n.t("sync:errors.notFound");
  if (lower.includes("decrypt") || lower.includes("authentication")) {
    return i18n.t("sync:errors.security");
  }

  if (isTechnicalSyncError(message)) {
    return i18n.t("sync:errors.technical");
  }

  return fallback;
}

export function logSyncError(context: string, error: unknown): void {
  const message = rawSyncErrorMessage(error);
  logger.error(`[DeviceSync] ${context}: ${message || "Unknown error"}`);
}
