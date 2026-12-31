import type { BackendSyncEngineStatusResult } from "@/adapters/types";
import { describe, expect, it } from "vitest";
import { SyncStates } from "../types";
import { deriveDeviceSyncStatus, unfinishedRestoreStateOf } from "../utils/device-sync-status";

function engine(
  overrides: Partial<BackendSyncEngineStatusResult> = {},
): BackendSyncEngineStatusResult {
  return {
    cursor: 12,
    lastPushAt: "2026-12-09T10:00:00Z",
    lastPullAt: "2026-12-09T10:05:00Z",
    lastError: null,
    consecutiveFailures: 0,
    nextRetryAt: null,
    lastCycleStatus: "ok",
    lastCycleDurationMs: 42,
    backgroundRunning: true,
    bootstrapRequired: false,
    busy: false,
    lastSuccessfulCheckAt: "2026-12-09T10:05:00Z",
    waitingToSend: 0,
    unresolvedOutgoing: 0,
    updateNeeded: false,
    paused: false,
    ...overrides,
  };
}

describe("deriveDeviceSyncStatus", () => {
  it("returns quiet/up_to_date when synced and idle", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine(),
      isOnline: true,
    });

    expect(result.tier).toBe("quiet");
    expect(result.reason).toBe("up_to_date");
    expect(result.labelKey).toBe("sync:quietStatus.upToDate");
    expect(result.dotClass).toBe("bg-success");
  });

  it("returns quiet/paused when sync is intentionally paused", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ paused: true, backgroundRunning: false }),
      isOnline: true,
    });

    expect(result.tier).toBe("quiet");
    expect(result.reason).toBe("paused");
    expect(result.paused).toBe(true);
    expect(result.labelKey).toBe("sync:status.syncPaused");
  });

  it("returns working/syncing when busy or changes are waiting to send", () => {
    const busyResult = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ busy: true }),
    });
    expect(busyResult.tier).toBe("working");
    expect(busyResult.reason).toBe("syncing");

    const queuedResult = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ waitingToSend: 3 }),
    });
    expect(queuedResult.tier).toBe("working");
    expect(queuedResult.reason).toBe("syncing");
    expect(queuedResult.waitingToSend).toBe(3);
  });

  it("returns working/offline when browser is offline without escalating to an error", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ consecutiveFailures: 2, lastError: "network timeout" }),
      isOnline: false,
    });

    expect(result.tier).toBe("working");
    expect(result.reason).toBe("offline");
    expect(result.labelKey).toBe("sync:quietStatus.offline");
  });

  it("returns needs_you/update_needed when a newer sync format is detected", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ updateNeeded: true, lastCycleStatus: "update_required" }),
    });

    expect(result.tier).toBe("needs_you");
    expect(result.reason).toBe("update_needed");
    expect(result.updateNeeded).toBe(true);
    expect(result.labelKey).toBe("sync:quietStatus.updateNeeded");
  });

  it("returns needs_you/unresolved_changes when unresolved outgoing items exist", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ unresolvedOutgoing: 3 }),
    });

    expect(result.tier).toBe("needs_you");
    expect(result.reason).toBe("unresolved_changes");
    expect(result.unresolvedCount).toBe(3);
    expect(result.labelKey).toBe("sync:quietStatus.unresolvedChanges");
  });

  it("returns needs_you/needs_reconnect when background cycle reports device_revoked", () => {
    const result = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ lastCycleStatus: "device_revoked", backgroundRunning: false }),
    });

    expect(result.tier).toBe("needs_you");
    expect(result.reason).toBe("needs_reconnect");
  });

  it("returns needs_you/needs_reconnect for STALE, RECOVERY, ORPHANED, and untrusted devices", () => {
    for (const syncState of [
      SyncStates.STALE,
      SyncStates.RECOVERY,
      SyncStates.ORPHANED,
      SyncStates.REGISTERED,
    ]) {
      const result = deriveDeviceSyncStatus({
        syncState,
        device: { trustState: "trusted" },
        engineStatus: null,
      });
      expect(result.tier).toBe("needs_you");
      expect(result.reason).toBe("needs_reconnect");
    }

    const untrustedReady = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "untrusted" },
      engineStatus: null,
    });
    expect(untrustedReady.tier).toBe("needs_you");
    expect(untrustedReady.reason).toBe("needs_reconnect");
  });

  it("does not escalate to red error on a single transient failure, only after 3+ consecutive failures", () => {
    const transient = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({
        consecutiveFailures: 1,
        lastCycleStatus: "error",
        lastError: "502 Bad Gateway",
      }),
      isOnline: true,
    });
    expect(transient.tier).toBe("working");
    expect(transient.reason).toBe("syncing");

    const persistent = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({
        consecutiveFailures: 3,
        lastCycleStatus: "error",
        lastError: "503 Service Unavailable",
      }),
      isOnline: true,
    });

    expect(persistent.tier).toBe("needs_you");
    expect(persistent.reason).toBe("error");
    expect(persistent.dotClass).toBe("bg-destructive");
  });

  it("surfaces clock_skew immediately as needs_you without waiting for 3 failures", () => {
    const skewed = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({
        consecutiveFailures: 1,
        lastCycleStatus: "clock_skew",
        lastError: "API error (401): DEVICE_SIGNATURE_EXPIRED: Request timestamp outside window",
      }),
      isOnline: true,
    });

    expect(skewed.tier).toBe("needs_you");
    expect(skewed.reason).toBe("clock_skew");
    expect(skewed.labelKey).toBe("sync:quietStatus.clockSkew");
    expect(skewed.descriptionKey).toBe("sync:quietStatus.clockSkewDescription");
    expect(skewed.dotClass).toBe("bg-warning");

    // Paused stays quiet even if the last cycle before pause hit clock_skew.
    const pausedSkew = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({
        paused: true,
        backgroundRunning: false,
        lastCycleStatus: "clock_skew",
      }),
      isOnline: true,
    });
    expect(pausedSkew.tier).toBe("quiet");
    expect(pausedSkew.reason).toBe("paused");
  });

  it("distinguishes portfolioSyncEnabled=false from paused while still surfacing revoked/stale trust", () => {
    const trustOnly = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({
        portfolioSyncEnabled: false,
        paused: false,
        backgroundRunning: false,
      }),
      isOnline: true,
    });
    expect(trustOnly.tier).toBe("quiet");
    expect(trustOnly.reason).toBe("not_enabled");
    expect(trustOnly.portfolioSyncEnabled).toBe(false);
    expect(trustOnly.paused).toBe(false);
    expect(trustOnly.labelKey).toBe("sync:status.portfolioSyncOff");

    const revoked = deriveDeviceSyncStatus({
      syncState: SyncStates.RECOVERY,
      device: { trustState: "revoked" },
      engineStatus: engine({
        portfolioSyncEnabled: false,
        paused: false,
        backgroundRunning: false,
      }),
      isOnline: true,
    });
    expect(revoked.tier).toBe("needs_you");
    expect(revoked.reason).toBe("needs_reconnect");
  });

  it("reports restore_needed across wait_snapshot when restore requires user action", () => {
    for (const phase of [
      "failed",
      "cancelled",
      "awaiting_consent",
      "awaiting_source_confirmation",
    ]) {
      const unfinishedRestore = unfinishedRestoreStateOf({ phase });
      expect(unfinishedRestore).toBe("needs_action");

      const derived = deriveDeviceSyncStatus({
        syncState: SyncStates.READY,
        device: { trustState: "trusted" },
        engineStatus: engine({ lastCycleStatus: "wait_snapshot", busy: false }),
        unfinishedRestore,
      });
      expect(derived.tier).toBe("needs_you");
      expect(derived.reason).toBe("restore_needed");
      expect(derived.labelKey).toBe("sync:quietStatus.restoreNeeded");
    }

    const running = deriveDeviceSyncStatus({
      syncState: SyncStates.READY,
      device: { trustState: "trusted" },
      engineStatus: engine({ lastCycleStatus: "wait_snapshot", busy: false }),
      unfinishedRestore: unfinishedRestoreStateOf({ phase: "downloading" }),
    });
    expect(running.tier).toBe("working");
    expect(running.reason).toBe("syncing");
    expect(unfinishedRestoreStateOf({ phase: "ready" })).toBe("none");
    expect(unfinishedRestoreStateOf(null)).toBe("none");
  });
});
