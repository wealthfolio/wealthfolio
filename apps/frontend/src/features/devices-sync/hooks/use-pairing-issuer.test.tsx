import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  BackendError,
  SYNC_PAIRING_SESSION_EXPIRED,
  SYNC_PAIRING_SESSION_INVALID,
} from "@/lib/backend-error";
import { SyncError, SyncErrorCodes } from "../types";
import { usePairingIssuer } from "./use-pairing-issuer";

const adapterMocks = vi.hoisted(() => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
    debug: vi.fn(),
    trace: vi.fn(),
  },
}));

const serviceMocks = vi.hoisted(() => ({
  syncService: {
    createPairingSession: vi.fn(),
    pollForClaimerConnection: vi.fn(),
    completePairingWithTransfer: vi.fn(),
    getPairingStatus: vi.fn(),
    cancelPairing: vi.fn(),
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

describe("usePairingIssuer", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    serviceMocks.syncService.createPairingSession.mockResolvedValue({
      handleId: "handle-issuer-1",
      pairingId: "pair-1",
      code: "XYZ789",
      keyVersion: 2,
      expiresAt: new Date(Date.now() + 600_000),
      status: "open",
      requireSas: true,
    });
    serviceMocks.syncService.pollForClaimerConnection.mockResolvedValue({
      claimed: true,
      claimerDeviceId: "claimer-1",
      sas: "654321",
      status: "claimed",
    });
    serviceMocks.syncService.completePairingWithTransfer.mockResolvedValue({
      remoteSeedPresent: null,
    });
    serviceMocks.syncService.getPairingStatus.mockResolvedValue("claimed");
    serviceMocks.syncService.cancelPairing.mockResolvedValue(undefined);
  });

  it("recovers from a lost completion response when server already reports completed", async () => {
    serviceMocks.syncService.completePairingWithTransfer.mockRejectedValueOnce(
      new Error("network lost"),
    );
    serviceMocks.syncService.getPairingStatus.mockResolvedValueOnce("completed");

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));
    expect(result.current.sas).toBe("654321");

    await act(async () => {
      await result.current.confirmSAS();
    });

    expect(serviceMocks.syncService.completePairingWithTransfer).toHaveBeenCalledWith(
      "handle-issuer-1",
    );
    expect(serviceMocks.syncService.getPairingStatus).toHaveBeenCalledWith("handle-issuer-1");
    expect(result.current.step).toBe("success");
    expect(result.current.error).toBeNull();
  });

  it("retries transfer with the same opaque handle after a transient failure", async () => {
    serviceMocks.syncService.completePairingWithTransfer
      .mockRejectedValueOnce(new Error("Snapshot upload failed"))
      .mockResolvedValueOnce({ remoteSeedPresent: null });
    serviceMocks.syncService.getPairingStatus.mockResolvedValueOnce("approved");

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await act(async () => {
      await result.current.confirmSAS();
    });
    expect(result.current.step).toBe("error");

    await act(async () => {
      await result.current.reset();
    });
    expect(serviceMocks.syncService.completePairingWithTransfer).toHaveBeenNthCalledWith(
      2,
      "handle-issuer-1",
    );
    expect(result.current.step).toBe("success");
  });

  it("recovers from a lost completion response during retry (reset)", async () => {
    serviceMocks.syncService.completePairingWithTransfer
      .mockRejectedValueOnce(new Error("Snapshot upload failed"))
      .mockRejectedValueOnce(new Error("network lost during retry"));
    serviceMocks.syncService.getPairingStatus
      .mockResolvedValueOnce("approved")
      .mockResolvedValueOnce("completed");

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await act(async () => {
      await result.current.confirmSAS();
    });
    expect(result.current.step).toBe("error");

    await act(async () => {
      await result.current.reset();
    });

    expect(serviceMocks.syncService.completePairingWithTransfer).toHaveBeenCalledTimes(2);
    expect(serviceMocks.syncService.getPairingStatus).toHaveBeenNthCalledWith(2, "handle-issuer-1");
    expect(result.current.step).toBe("success");
    expect(result.current.error).toBeNull();
  });

  it("cancels using the opaque handle when SAS is rejected", async () => {
    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await act(async () => {
      await result.current.rejectSAS();
    });

    expect(serviceMocks.syncService.cancelPairing).toHaveBeenCalledWith("handle-issuer-1");
    expect(result.current.step).toBe("idle");
  });

  it("resets to idle instead of resubmitting an expired or invalid handle on Retry", async () => {
    serviceMocks.syncService.completePairingWithTransfer.mockRejectedValueOnce(
      new BackendError(SYNC_PAIRING_SESSION_EXPIRED),
    );
    serviceMocks.syncService.getPairingStatus.mockRejectedValueOnce(
      new BackendError(SYNC_PAIRING_SESSION_INVALID),
    );

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await act(async () => {
      await result.current.confirmSAS();
    });
    expect(result.current.step).toBe("error");

    await act(async () => {
      await result.current.reset();
    });

    expect(serviceMocks.syncService.completePairingWithTransfer).toHaveBeenCalledTimes(1);
    expect(result.current.step).toBe("idle");
  });

  it("cancels a late-arriving session when cancelled or unmounted during code generation", async () => {
    let resolveCreate!: (value: unknown) => void;
    serviceMocks.syncService.createPairingSession.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveCreate = resolve;
        }),
    );

    const { result, unmount } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    let startPromise!: Promise<void>;
    act(() => {
      startPromise = result.current.startPairing();
    });

    await act(async () => {
      await result.current.cancel();
    });
    unmount();

    await act(async () => {
      resolveCreate({
        handleId: "late-issuer-handle",
        pairingId: "pair-late",
        code: "LATE99",
        keyVersion: 2,
        expiresAt: new Date(Date.now() + 600_000),
        status: "open",
        requireSas: true,
      });
      await startPromise;
    });

    expect(serviceMocks.syncService.cancelPairing).toHaveBeenCalledWith("late-issuer-handle");
  });

  it("surfaces cancellation when claimer cancels while issuer is waiting on verify_sas", async () => {
    serviceMocks.syncService.pollForClaimerConnection
      .mockResolvedValueOnce({
        claimed: true,
        claimerDeviceId: "claimer-1",
        sas: "654321",
        status: "claimed",
      })
      .mockRejectedValue(
        new SyncError(SyncErrorCodes.PAIRING_ENDED, "Pairing was cancelled", false),
      );

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await waitFor(() => expect(result.current.step).toBe("error"), { timeout: 4000 });
    expect(result.current.error).toBe("Pairing was cancelled");
  });

  it("surfaces cancellation instead of raw forbidden error when confirmSAS races with claimer cancel", async () => {
    serviceMocks.syncService.completePairingWithTransfer.mockRejectedValueOnce(
      new Error("API error (403): AUTHZ_FORBIDDEN: Pairing session is cancelled"),
    );
    serviceMocks.syncService.getPairingStatus.mockResolvedValueOnce("cancelled");

    const { result } = renderHook(() => usePairingIssuer(), {
      wrapper: createWrapper(),
    });

    await act(async () => {
      await result.current.startPairing();
    });
    await waitFor(() => expect(result.current.step).toBe("verify_sas"));

    await act(async () => {
      await result.current.confirmSAS();
    });

    expect(result.current.step).toBe("error");
    expect(result.current.error).toBe("Pairing was cancelled");
  });
});
