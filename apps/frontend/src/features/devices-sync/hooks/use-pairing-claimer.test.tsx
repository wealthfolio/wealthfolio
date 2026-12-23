import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  BackendError,
  SYNC_IDENTITY_CHANGED,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_INVALID,
} from "@/lib/backend-error";
import { usePairingClaimer } from "./use-pairing-claimer";

const adapterMocks = vi.hoisted(() => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
    debug: vi.fn(),
    trace: vi.fn(),
  },
  beginPairingRestore: vi.fn(),
  getDeviceSyncRestore: vi.fn(),
  startDeviceSyncRestore: vi.fn(),
  approveDeviceSyncRestore: vi.fn(),
  retryDeviceSyncRestore: vi.fn(),
  cancelDeviceSyncRestore: vi.fn(),
  listenDeviceSyncRestore: vi.fn(),
}));

const serviceMocks = vi.hoisted(() => ({
  syncService: {
    claimPairingSession: vi.fn(),
    pollForKeyBundle: vi.fn(),
    cancelPairing: vi.fn(),
    clearSyncData: vi.fn(),
  },
}));

vi.mock("@/adapters", () => adapterMocks);
vi.mock("../services/sync-service", () => serviceMocks);

function createWrapper() {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
    },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
  };
}

const restoreOperation = {
  operationId: "op-1",
  revision: 2,
  phase: "awaiting_consent",
  snapshot: { snapshotId: "snap-1", oplogSeq: 42, createdAt: "2026-04-29T12:01:00Z" },
  error: null,
  replaced: false,
};

describe("usePairingClaimer", () => {
  beforeEach(() => {
    vi.clearAllMocks();

    serviceMocks.syncService.claimPairingSession.mockResolvedValue({
      handleId: "handle-1",
      pairingId: "pair-1",
      sas: "123456",
      e2eeKeyVersion: 2,
      requireSas: true,
      expiresAt: new Date("2026-04-29T12:00:00Z"),
      status: "approved",
    });
    serviceMocks.syncService.pollForKeyBundle.mockResolvedValue({
      received: true,
      keyVersion: 2,
      status: "completed",
    });
    serviceMocks.syncService.cancelPairing.mockResolvedValue(undefined);
    serviceMocks.syncService.clearSyncData.mockResolvedValue(undefined);
    adapterMocks.listenDeviceSyncRestore.mockResolvedValue(async () => {});
    adapterMocks.getDeviceSyncRestore.mockResolvedValue(null);
    adapterMocks.beginPairingRestore.mockResolvedValue(restoreOperation);
  });

  it("shows preparation after approval but waits for keys before restoring", async () => {
    serviceMocks.syncService.pollForKeyBundle.mockResolvedValue({
      received: false,
      status: "approved",
    });
    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });
    await waitFor(() => expect(result.current.step).toBe("preparing"));
    expect(result.current.sas).toBe("123456");
    expect(adapterMocks.beginPairingRestore).not.toHaveBeenCalled();

    serviceMocks.syncService.pollForKeyBundle.mockResolvedValue({
      received: true,
      status: "completed",
      keyVersion: 2,
    });
    await waitFor(() => expect(result.current.step).toBe("restoring"), { timeout: 4000 });
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledTimes(1);
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledWith("handle-1");
  });

  it("hands restoration to the runtime by opaque handle after key exchange", async () => {
    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });

    await waitFor(() => expect(result.current.step).toBe("restoring"));
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledTimes(1);
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledWith("handle-1");
    expect(result.current.operation?.operationId).toBe("op-1");
    expect(result.current.operation?.phase).toBe("awaiting_consent");
  });

  it("leaves a handed-off restore running when the pairing window is dismissed", async () => {
    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });
    await waitFor(() => expect(result.current.step).toBe("restoring"));

    await act(async () => {
      await result.current.cancel();
    });

    expect(serviceMocks.syncService.cancelPairing).not.toHaveBeenCalled();
    expect(serviceMocks.syncService.clearSyncData).not.toHaveBeenCalled();
    expect(adapterMocks.cancelDeviceSyncRestore).not.toHaveBeenCalled();
    expect(result.current.step).toBe("enter_code");
  });

  it("cancels the pairing session by opaque handle when dismissed before keys arrive", async () => {
    serviceMocks.syncService.pollForKeyBundle.mockResolvedValue({
      received: false,
      status: "claimed",
    });
    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });
    await waitFor(() => expect(result.current.step).toBe("waiting_keys"));

    await act(async () => {
      await result.current.cancel();
    });

    expect(serviceMocks.syncService.cancelPairing).toHaveBeenCalledWith("handle-1");
    expect(adapterMocks.beginPairingRestore).not.toHaveBeenCalled();
  });

  it("reports an error when pairing confirmation fails and retries with the existing handle", async () => {
    adapterMocks.beginPairingRestore
      .mockRejectedValueOnce(new Error("confirm failed (502)"))
      .mockResolvedValueOnce(restoreOperation);

    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });

    await waitFor(() => expect(result.current.step).toBe("error"));
    expect(result.current.error).toBe("confirm failed (502)");
    expect(result.current.operation).toBeNull();

    act(() => {
      result.current.retry();
    });

    await waitFor(() => expect(result.current.step).toBe("restoring"));
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledTimes(2);
    expect(adapterMocks.beginPairingRestore).toHaveBeenNthCalledWith(2, "handle-1");
    expect(result.current.operation?.operationId).toBe("op-1");
  });

  it.each([SYNC_PAIRING_SESSION_INVALID, SYNC_PAIRING_SESSION_EXPIRED, SYNC_IDENTITY_CHANGED])(
    "returns to code entry on retry for terminal backend error %s",
    async (code) => {
      adapterMocks.beginPairingRestore.mockRejectedValueOnce(new BackendError(code));

      const { result } = renderHook(() => usePairingClaimer(), {
        wrapper: createWrapper(),
      });

      await act(async () => {
        await result.current.submitCode("ABC123");
      });

      await waitFor(() => expect(result.current.step).toBe("error"));

      act(() => {
        result.current.retry();
      });

      expect(result.current.step).toBe("enter_code");
      expect(adapterMocks.beginPairingRestore).toHaveBeenCalledTimes(1);
    },
  );

  // A mistyped or expired code returns to code entry instead of a failure screen.
  it("keeps the user on code entry when the code is rejected", async () => {
    serviceMocks.syncService.claimPairingSession.mockRejectedValueOnce(
      new Error("Invalid pairing code"),
    );
    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });

    expect(result.current.step).toBe("enter_code");
    expect(result.current.error).toBe("Invalid pairing code");
  });

  it("retries the same handle after a transient SECRET_STORE_UNAVAILABLE error", async () => {
    adapterMocks.beginPairingRestore
      .mockRejectedValueOnce(new BackendError("SECRET_STORE_UNAVAILABLE"))
      .mockResolvedValueOnce(restoreOperation);

    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });
    await waitFor(() => expect(result.current.step).toBe("error"));

    act(() => {
      result.current.retry();
    });

    await waitFor(() => expect(result.current.step).toBe("restoring"));
    expect(adapterMocks.beginPairingRestore).toHaveBeenCalledTimes(2);
    expect(adapterMocks.beginPairingRestore).toHaveBeenNthCalledWith(2, "handle-1");
  });

  it("cancels a late-arriving claimer session when cancelled while connecting", async () => {
    let resolveClaim!: (value: unknown) => void;
    serviceMocks.syncService.claimPairingSession.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveClaim = resolve;
        }),
    );

    const { result, unmount } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    let claimPromise!: Promise<void>;
    act(() => {
      claimPromise = result.current.submitCode("ABC123");
    });

    await act(async () => {
      await result.current.cancel();
    });
    unmount();

    await act(async () => {
      resolveClaim({
        handleId: "late-claimer-handle",
        pairingId: "pair-late",
        sas: "123456",
        e2eeKeyVersion: 2,
        requireSas: true,
        expiresAt: new Date(Date.now() + 600_000),
        status: "claimed",
      });
      await claimPromise;
    });

    expect(serviceMocks.syncService.cancelPairing).toHaveBeenCalledWith("late-claimer-handle");
  });

  it("surfaces a clear cancellation message when the issuer cancels before keys arrive", async () => {
    serviceMocks.syncService.pollForKeyBundle.mockResolvedValue({
      received: false,
      status: "cancelled",
    });

    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("ABC123");
    });

    await waitFor(() => expect(result.current.step).toBe("error"));
    expect(result.current.error).toBe("Pairing was cancelled");
  });

  it("completes trust-first pairing cleanly without starting a portfolio restore", async () => {
    adapterMocks.beginPairingRestore.mockResolvedValueOnce(null);
    serviceMocks.syncService.claimPairingSession.mockResolvedValueOnce({
      handleId: "handle-trust-1",
      pairingId: "pair-trust-1",
      sas: "123456",
      e2eeKeyVersion: 2,
      requireSas: true,
      expiresAt: new Date("2026-04-29T12:00:00Z"),
      status: "claimed",
    });

    const { result } = renderHook(() => usePairingClaimer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.submitCode("TRUST1");
    });

    expect(serviceMocks.syncService.claimPairingSession).toHaveBeenCalledWith("TRUST1");
    await waitFor(() => expect(result.current.step).toBe("success"));
    expect(result.current.operation).toBeNull();
  });
});
