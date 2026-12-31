import type { BackendSyncEngineStatusResult } from "@/adapters/types";
import { useEffect, useState } from "react";
import { SyncStates, type Device, type DeviceSyncState } from "../types";

export function useOnlineStatus(): boolean {
  const [isOnline, setIsOnline] = useState<boolean>(() =>
    typeof navigator === "undefined" ? true : navigator.onLine,
  );

  useEffect(() => {
    if (typeof window === "undefined") return;
    const handleOnline = () => setIsOnline(true);
    const handleOffline = () => setIsOnline(false);
    window.addEventListener("online", handleOnline);
    window.addEventListener("offline", handleOffline);
    return () => {
      window.removeEventListener("online", handleOnline);
      window.removeEventListener("offline", handleOffline);
    };
  }, []);

  return isOnline;
}

export type DeviceSyncTier = "quiet" | "working" | "needs_you";
export type UnfinishedRestoreState = "none" | "running" | "needs_action";

export function unfinishedRestoreStateOf(
  operation: { phase: string } | null | undefined,
): UnfinishedRestoreState {
  if (!operation || operation.phase === "ready") return "none";
  if (
    operation.phase === "awaiting_consent" ||
    operation.phase === "awaiting_source_confirmation" ||
    operation.phase === "failed" ||
    operation.phase === "cancelled"
  ) {
    return "needs_action";
  }
  return "running";
}

export type DeviceSyncStatusReason =
  | "not_enabled"
  | "up_to_date"
  | "paused"
  | "syncing"
  | "offline"
  | "update_needed"
  | "clock_skew"
  | "unresolved_changes"
  | "needs_reconnect"
  | "restore_needed"
  | "error";

export interface DerivedDeviceSyncStatus {
  tier: DeviceSyncTier;
  reason: DeviceSyncStatusReason;
  labelKey: string;
  descriptionKey: string | null;
  dotClass: string;
  paused: boolean;
  portfolioSyncEnabled: boolean;
  busy: boolean;
  waitingToSend: number;
  unresolvedOutgoing: number;
  unresolvedCount: number;
  updateNeeded: boolean;
  lastCheckedAt: string | null;
}

export interface DeriveDeviceSyncStatusInput {
  syncState: DeviceSyncState;
  device: Pick<Device, "trustState"> | null;
  engineStatus: BackendSyncEngineStatusResult | null;
  isOnline?: boolean;
  /** Active unfinished restore state so setup status does not contradict engine status. */
  unfinishedRestore?: UnfinishedRestoreState;
}

/**
 * Maps raw sync state and engine telemetry into the 3-tier Quiet UX model:
 * - quiet: healthy or intentionally paused (never interrupts the user)
 * - working: actively syncing or waiting for network connectivity
 * - needs_you: requires explicit user action (update app, retry stuck items, reconnect, restore)
 */
export function deriveDeviceSyncStatus({
  syncState,
  device,
  engineStatus,
  isOnline = true,
  unfinishedRestore = "none",
}: DeriveDeviceSyncStatusInput): DerivedDeviceSyncStatus {
  const paused = engineStatus?.paused === true;
  const portfolioSyncEnabled = engineStatus?.portfolioSyncEnabled !== false;
  const busy = engineStatus?.busy === true;
  const waitingToSend = engineStatus?.waitingToSend ?? 0;
  const unresolvedOutgoing = engineStatus?.unresolvedOutgoing ?? 0;
  const unresolvedCount = unresolvedOutgoing;
  const updateNeeded =
    engineStatus?.updateNeeded === true || engineStatus?.lastCycleStatus === "update_required";
  const lastCheckedAt =
    engineStatus?.lastSuccessfulCheckAt ??
    engineStatus?.lastPullAt ??
    engineStatus?.lastPushAt ??
    null;

  const base = {
    paused,
    portfolioSyncEnabled,
    busy,
    waitingToSend,
    unresolvedOutgoing,
    unresolvedCount,
    updateNeeded,
    lastCheckedAt,
  };

  if (syncState === SyncStates.FRESH) {
    return {
      ...base,
      tier: "quiet",
      reason: "not_enabled",
      labelKey: "sync:status.notConnected",
      descriptionKey: null,
      dotClass: "bg-muted-foreground",
    };
  }

  if (
    syncState === SyncStates.STALE ||
    syncState === SyncStates.RECOVERY ||
    syncState === SyncStates.ORPHANED ||
    syncState === SyncStates.REGISTERED ||
    (syncState === SyncStates.READY && device?.trustState === "untrusted") ||
    engineStatus?.lastCycleStatus === "not_ready" ||
    engineStatus?.lastCycleStatus === "device_revoked" ||
    engineStatus?.lastCycleStatus === "key_version_mismatch"
  ) {
    return {
      ...base,
      tier: "needs_you",
      reason: "needs_reconnect",
      labelKey: "sync:quietStatus.needsReconnect",
      descriptionKey: "sync:quietStatus.needsReconnectDescription",
      dotClass: "bg-warning",
    };
  }

  if (!portfolioSyncEnabled) {
    return {
      ...base,
      tier: "quiet",
      reason: "not_enabled",
      labelKey: "sync:status.portfolioSyncOff",
      descriptionKey: "sync:quietStatus.portfolioSyncOffDescription",
      dotClass: "bg-muted-foreground",
    };
  }

  if (updateNeeded) {
    return {
      ...base,
      tier: "needs_you",
      reason: "update_needed",
      labelKey: "sync:quietStatus.updateNeeded",
      descriptionKey: "sync:quietStatus.updateNeededDescription",
      dotClass: "bg-warning",
    };
  }

  if (unfinishedRestore === "needs_action") {
    return {
      ...base,
      tier: "needs_you",
      reason: "restore_needed",
      labelKey: "sync:quietStatus.restoreNeeded",
      descriptionKey: "sync:quietStatus.restoreNeededDescription",
      dotClass: "bg-warning",
    };
  }

  if (unfinishedRestore === "running") {
    return {
      ...base,
      tier: "working",
      reason: "syncing",
      labelKey: "sync:quietStatus.syncing",
      descriptionKey: null,
      dotClass: "bg-warning",
    };
  }

  if (paused) {
    return {
      ...base,
      tier: "quiet",
      reason: "paused",
      labelKey: "sync:status.syncPaused",
      descriptionKey: "sync:quietStatus.pausedDescription",
      dotClass: "bg-muted-foreground",
    };
  }

  if (engineStatus?.lastCycleStatus === "clock_skew") {
    return {
      ...base,
      tier: "needs_you",
      reason: "clock_skew",
      labelKey: "sync:quietStatus.clockSkew",
      descriptionKey: "sync:quietStatus.clockSkewDescription",
      dotClass: "bg-warning",
    };
  }

  if (unresolvedCount > 0) {
    return {
      ...base,
      tier: "needs_you",
      reason: "unresolved_changes",
      labelKey: "sync:quietStatus.unresolvedChanges",
      descriptionKey: "sync:quietStatus.unresolvedChangesDescription",
      dotClass: "bg-warning",
    };
  }

  if (engineStatus?.lastCycleStatus === "stale_cursor") {
    return {
      ...base,
      tier: "needs_you",
      reason: "restore_needed",
      labelKey: "sync:quietStatus.restoreNeeded",
      descriptionKey: "sync:quietStatus.restoreNeededDescription",
      dotClass: "bg-warning",
    };
  }

  if (!isOnline) {
    return {
      ...base,
      tier: "working",
      reason: "offline",
      labelKey: "sync:quietStatus.offline",
      descriptionKey: "sync:quietStatus.offlineDescription",
      dotClass: "bg-muted-foreground",
    };
  }

  if (engineStatus && engineStatus.consecutiveFailures >= 3) {
    return {
      ...base,
      tier: "needs_you",
      reason: "error",
      labelKey: "sync:status.syncError",
      descriptionKey: "sync:quietStatus.errorDescription",
      dotClass: "bg-destructive",
    };
  }

  if (
    busy ||
    waitingToSend > 0 ||
    engineStatus?.lastCycleStatus === "wait_snapshot" ||
    (engineStatus !== null &&
      engineStatus.backgroundRunning &&
      engineStatus.lastCycleStatus !== "ok" &&
      engineStatus.lastCycleStatus !== null)
  ) {
    return {
      ...base,
      tier: "working",
      reason: "syncing",
      labelKey: "sync:quietStatus.syncing",
      descriptionKey: null,
      dotClass: "bg-warning",
    };
  }

  if (engineStatus && !engineStatus.backgroundRunning) {
    return {
      ...base,
      tier: "quiet",
      reason: "paused",
      labelKey: "sync:status.syncPaused",
      descriptionKey: "sync:quietStatus.pausedDescription",
      dotClass: "bg-muted-foreground",
    };
  }

  return {
    ...base,
    tier: "quiet",
    reason: "up_to_date",
    labelKey: "sync:quietStatus.upToDate",
    descriptionKey: null,
    dotClass: "bg-success",
  };
}
