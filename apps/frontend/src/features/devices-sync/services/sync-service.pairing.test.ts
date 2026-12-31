import { beforeEach, describe, expect, it, vi } from "vitest";

const adapterMocks = vi.hoisted(() => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
    debug: vi.fn(),
    trace: vi.fn(),
  },
  getDeviceSyncState: vi.fn(),
  getDeviceSyncIdentityStatus: vi.fn(),
  enableDeviceSync: vi.fn(),
  clearDeviceSyncData: vi.fn(),
  reinitializeDeviceSync: vi.fn(),
  getSyncEngineStatus: vi.fn(),
  deviceSyncGenerateSnapshotNow: vi.fn(),
  syncTriggerCycle: vi.fn(),
  deviceSyncStartBackgroundEngine: vi.fn(),
  deviceSyncStopBackgroundEngine: vi.fn(),
  getDevice: vi.fn(),
  listDevices: vi.fn(),
  updateDevice: vi.fn(),
  deleteDevice: vi.fn(),
  revokeDevice: vi.fn(),
  resetTeamSync: vi.fn(),
  startPairingSession: vi.fn(),
  pollPairingSession: vi.fn(),
  cancelPairingSession: vi.fn(),
  claimPairingSession: vi.fn(),
  pollPairingKeys: vi.fn(),
  completePairingWithTransfer: vi.fn(),
  getPairingSourceStatus: vi.fn(),
  setDeviceSyncPaused: vi.fn(),
  retryDeviceSyncUnresolved: vi.fn(),
  dismissDeviceSyncUnresolved: vi.fn(),
  getDeviceSyncReport: vi.fn(),
}));

vi.mock("@/adapters", () => adapterMocks);

import { BackendError, DEVICE_LIMIT_EXCEEDED } from "@/lib/backend-error";
import { SyncErrorCodes } from "../types";
import { syncService } from "./sync-service";

describe("syncService pairing (Rust-owned secrets)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("createPairingSession returns only sanitized display fields and an opaque handle", async () => {
    adapterMocks.startPairingSession.mockResolvedValue({
      handleId: "handle-1",
      pairingId: "pair-1",
      code: "ABC234",
      keyVersion: 7,
      expiresAt: "2026-12-15T12:10:00Z",
      requireSas: true,
    });

    const session = await syncService.createPairingSession();

    expect(session.handleId).toBe("handle-1");
    expect(session.pairingId).toBe("pair-1");
    expect(session.code).toBe("ABC234");
    expect(Object.keys(session)).not.toContain("ephemeralSecretKey");
    expect(Object.keys(session)).not.toContain("sessionKey");
    expect(Object.keys(session)).not.toContain("rootKey");
  });

  it("completePairingWithTransfer passes only the opaque handle to backend", async () => {
    adapterMocks.completePairingWithTransfer.mockResolvedValue({ success: true });

    const result = await syncService.completePairingWithTransfer("handle-1");

    expect(adapterMocks.completePairingWithTransfer).toHaveBeenCalledWith("handle-1");
    expect(result.remoteSeedPresent).toBeNull();
  });

  it("maps restore-required snapshot errors to a typed sync error", async () => {
    adapterMocks.completePairingWithTransfer.mockRejectedValue(
      new Error(
        "SYNC_SOURCE_RESTORE_REQUIRED: Local sync state is ahead of the last confirmed sync state on the server. Use this device to restore sync before connecting another device.",
      ),
    );

    await expect(syncService.completePairingWithTransfer("handle-restore")).rejects.toMatchObject({
      code: SyncErrorCodes.SOURCE_RESTORE_REQUIRED,
    });
  });

  it("resetSync delegates both remote reset and local cleanup to resetTeamSync", async () => {
    adapterMocks.resetTeamSync.mockResolvedValue({
      success: true,
      keyVersion: 4,
      resetAt: "2026-12-15T12:00:00Z",
    });

    const result = await syncService.resetSync("user_request");

    expect(adapterMocks.resetTeamSync).toHaveBeenCalledWith("user_request");
    expect(adapterMocks.clearDeviceSyncData).not.toHaveBeenCalled();
    expect(result).toEqual({ keyVersion: 4 });
  });

  it("listDevices still returns devices when local identity lookup temporarily fails", async () => {
    adapterMocks.getDeviceSyncIdentityStatus.mockRejectedValueOnce(
      new Error("SECRET_STORE_UNAVAILABLE"),
    );
    adapterMocks.listDevices.mockResolvedValueOnce([
      {
        id: "dev-1",
        userId: "user-1",
        displayName: "MacBook",
        platform: "macos",
        devicePublicKey: null,
        trustState: "trusted",
        trustedKeyVersion: 2,
        osVersion: null,
        appVersion: null,
        lastSeenAt: null,
        createdAt: "2026-12-15T12:00:00Z",
      },
    ]);

    const devices = await syncService.listDevices();

    expect(adapterMocks.listDevices).toHaveBeenCalledTimes(1);
    expect(devices).toHaveLength(1);
    expect(devices[0].isCurrent).toBe(false);
  });

  it("preserves DEVICE_LIMIT_EXCEEDED on enableSync instead of falling back to INIT_FAILED", async () => {
    adapterMocks.enableDeviceSync.mockRejectedValueOnce(new BackendError(DEVICE_LIMIT_EXCEEDED));
    await expect(syncService.enableSync()).rejects.toMatchObject({
      code: DEVICE_LIMIT_EXCEEDED,
    });

    adapterMocks.enableDeviceSync.mockRejectedValueOnce(
      "API error (403): DEVICE_LIMIT_EXCEEDED: max 6 devices",
    );
    await expect(syncService.enableSync()).rejects.toMatchObject({
      code: DEVICE_LIMIT_EXCEEDED,
    });
  });
});
