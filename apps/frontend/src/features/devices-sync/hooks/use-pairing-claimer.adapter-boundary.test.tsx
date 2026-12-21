import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const tauriMocks = vi.hoisted(() => ({
  rawInvoke: vi.fn(),
  profileFetch: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauriMocks.rawInvoke,
}));

vi.mock("@tauri-apps/plugin-log", () => ({
  debug: vi.fn(),
  error: vi.fn(),
  info: vi.fn(),
  trace: vi.fn(),
  warn: vi.fn(),
}));

vi.mock("@/features/profiles/session", () => ({
  profileScope: () => "scope-1",
  revokeProfileSession: vi.fn(),
  profileFetch: tauriMocks.profileFetch,
}));

vi.mock("@/lib/auth-token", () => ({
  notifyUnauthorized: vi.fn(),
}));

import { tauriInvoke } from "../../../adapters/tauri/core";
import { invoke as webInvoke } from "../../../adapters/web/core";

const runtimeAdapter = vi.hoisted(() => ({
  mode: "tauri" as "tauri" | "web",
}));

vi.mock("@/adapters", () => ({
  logger: {
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
    debug: vi.fn(),
    trace: vi.fn(),
  },
  beginPairingRestore: (handleId: string) =>
    runtimeAdapter.mode === "tauri"
      ? tauriInvoke("device_sync_begin_pairing_restore", { handleId })
      : webInvoke("device_sync_begin_pairing_restore", { handleId }),
  getDeviceSyncRestore: vi.fn().mockResolvedValue(null),
  startDeviceSyncRestore: vi.fn(),
  approveDeviceSyncRestore: vi.fn(),
  retryDeviceSyncRestore: vi.fn(),
  cancelDeviceSyncRestore: vi.fn(),
  listenDeviceSyncRestore: vi.fn().mockResolvedValue(async () => {}),
}));

const serviceMocks = vi.hoisted(() => ({
  syncService: {
    claimPairingSession: vi.fn(),
    pollForKeyBundle: vi.fn(),
    cancelPairing: vi.fn(),
    clearSyncData: vi.fn(),
  },
}));

vi.mock("../services/sync-service", () => serviceMocks);

import { SyncError } from "../types";
import { userFacingSyncErrorMessage } from "../utils/error-messages";
import { usePairingClaimer } from "./use-pairing-claimer";
import i18n from "i18next";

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

describe("usePairingClaimer real Tauri and Web adapter error boundaries", () => {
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
  });

  it.each([
    "SYNC_PAIRING_SESSION_EXPIRED: Pairing session expired",
    "SYNC_PAIRING_SESSION_INVALID: Pairing session is no longer active",
    "SYNC_IDENTITY_CHANGED: Restart device sync setup.",
  ])("Tauri adapter preserves %s so Retry returns to code entry", async (rustError) => {
    runtimeAdapter.mode = "tauri";
    tauriMocks.rawInvoke.mockRejectedValueOnce(rustError);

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
    expect(tauriMocks.rawInvoke).toHaveBeenCalledTimes(1);
  });

  it("Tauri adapter retries with the same handle after a transient internal failure", async () => {
    runtimeAdapter.mode = "tauri";
    tauriMocks.rawInvoke
      .mockRejectedValueOnce("API error (502): upstream gateway lost response")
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
    expect(tauriMocks.rawInvoke).toHaveBeenCalledTimes(2);
    expect(tauriMocks.rawInvoke).toHaveBeenNthCalledWith(2, "device_sync_begin_pairing_restore", {
      handleId: "handle-1",
      scopeId: "scope-1",
    });
  });

  it.each([
    "SYNC_PAIRING_SESSION_EXPIRED",
    "SYNC_PAIRING_SESSION_INVALID",
    "SYNC_IDENTITY_CHANGED",
  ])("Web adapter preserves HTTP 400 %s so Retry returns to code entry", async (errorCode) => {
    runtimeAdapter.mode = "web";
    tauriMocks.profileFetch.mockResolvedValueOnce(
      new Response(JSON.stringify({ errorCode, message: "Terminal pairing refusal" }), {
        status: 400,
        headers: { "content-type": "application/json" },
      }),
    );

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
    expect(tauriMocks.profileFetch).toHaveBeenCalledTimes(1);
  });

  it("Web adapter retries with the same handle after an HTTP 502 transient failure", async () => {
    runtimeAdapter.mode = "web";
    tauriMocks.profileFetch
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ errorCode: "internal_error", message: "Bad gateway" }), {
          status: 502,
          headers: { "content-type": "application/json" },
        }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify(restoreOperation), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );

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
    expect(tauriMocks.profileFetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    [
      "tauri" as const,
      "PAIRING_INVALID_CODE",
      "API error (400): PAIRING_INVALID_CODE: Invalid or already used pairing code",
      "sync:errors.invalidCode",
    ],
    [
      "web" as const,
      "PAIRING_INVALID_CODE",
      JSON.stringify({
        errorCode: "PAIRING_INVALID_CODE",
        message: "This pairing code is invalid or no longer active.",
      }),
      "sync:errors.invalidCode",
    ],
    [
      "tauri" as const,
      "PAIRING_SESSION_EXPIRED",
      "API error (400): PAIRING_SESSION_EXPIRED: Pairing session expired",
      "sync:errors.expired",
    ],
    [
      "web" as const,
      "PAIRING_SESSION_EXPIRED",
      JSON.stringify({
        errorCode: "PAIRING_SESSION_EXPIRED",
        message: "This pairing session has expired.",
      }),
      "sync:errors.expired",
    ],
  ])(
    "%s adapter preserves %s during code claim for localized display",
    async (mode, expectedCode, payload, expectedTranslationKey) => {
      runtimeAdapter.mode = mode;
      serviceMocks.syncService.claimPairingSession.mockImplementationOnce(async (code: string) => {
        try {
          if (mode === "tauri") {
            tauriMocks.rawInvoke.mockRejectedValueOnce(payload);
            await tauriInvoke("claim_pairing_session", { code });
          } else {
            tauriMocks.profileFetch.mockResolvedValueOnce(
              new Response(payload, {
                status: 400,
                headers: { "content-type": "application/json" },
              }),
            );
            await webInvoke("claim_pairing_session", { code });
          }
          throw new Error("expected claim failure");
        } catch (err) {
          throw SyncError.from(err);
        }
      });

      const { result } = renderHook(() => usePairingClaimer(), {
        wrapper: createWrapper(),
      });

      await act(async () => {
        await result.current.submitCode("CANCEL");
      });

      expect(result.current.step).toBe("enter_code");
      expect(result.current.error).toBe(expectedCode);
      expect(userFacingSyncErrorMessage(result.current.error)).toBe(i18n.t(expectedTranslationKey));
    },
  );

  it.each([
    ["tauri" as const, "reset_portfolio_sync_data", "RECENT_AUTH_REQUIRED", "RECENT_AUTH_REQUIRED"],
    [
      "tauri" as const,
      "reset_portfolio_sync_data",
      "RECENT_AUTH_REQUIRED",
      "API error (403): RECENT_AUTH_REQUIRED: Recent interactive sign-in required",
    ],
    [
      "web" as const,
      "reset_portfolio_sync_data",
      "RECENT_AUTH_REQUIRED",
      JSON.stringify({
        errorCode: "RECENT_AUTH_REQUIRED",
        message: "Sign in again to complete this security update.",
      }),
    ],
    [
      "tauri" as const,
      "reset_portfolio_sync_data",
      "DEVICE_SIGNATURE_EXPIRED",
      "DEVICE_SIGNATURE_EXPIRED",
    ],
    [
      "tauri" as const,
      "reset_portfolio_sync_data",
      "DEVICE_SIGNATURE_EXPIRED",
      "API error (401): DEVICE_SIGNATURE_EXPIRED: Request timestamp outside allowed window",
    ],
    [
      "web" as const,
      "reset_portfolio_sync_data",
      "DEVICE_SIGNATURE_EXPIRED",
      JSON.stringify({
        errorCode: "DEVICE_SIGNATURE_EXPIRED",
        message: "Your device's date and time are out of sync.",
      }),
    ],
    [
      "tauri" as const,
      "bind_device_signing_key",
      "SIGNING_KEY_ALREADY_BOUND",
      "SIGNING_KEY_ALREADY_BOUND",
    ],
    [
      "web" as const,
      "bind_device_signing_key",
      "SIGNING_KEY_ALREADY_BOUND",
      JSON.stringify({
        errorCode: "SIGNING_KEY_ALREADY_BOUND",
        message: "This device already has a signing key bound.",
      }),
    ],
    ["tauri" as const, "bind_device_signing_key", "SIGNING_KEY_INVALID", "SIGNING_KEY_INVALID"],
    [
      "web" as const,
      "bind_device_signing_key",
      "SIGNING_KEY_INVALID",
      JSON.stringify({
        errorCode: "SIGNING_KEY_INVALID",
        message: "Device signing key verification failed.",
      }),
    ],
    [
      "tauri" as const,
      "bind_device_signing_key",
      "SECRET_STORE_UNAVAILABLE",
      "SECRET_STORE_UNAVAILABLE",
    ],
    [
      "web" as const,
      "bind_device_signing_key",
      "SECRET_STORE_UNAVAILABLE",
      JSON.stringify({
        errorCode: "SECRET_STORE_UNAVAILABLE",
        message: "Secure credential storage is unavailable or full.",
      }),
    ],
    [
      "tauri" as const,
      "claim_pairing_session",
      "PAIRING_SIGNATURE_INVALID",
      "PAIRING_SIGNATURE_INVALID",
    ],
  ])(
    "%s adapter preserves %s (%s) as a typed BackendError without collapsing to internal_error",
    async (mode, command, expectedCode, payload) => {
      if (mode === "tauri") {
        tauriMocks.rawInvoke.mockRejectedValueOnce(payload);
        await expect(tauriInvoke(command)).rejects.toMatchObject({
          name: "BackendError",
          errorCode: expectedCode,
        });
      } else {
        tauriMocks.profileFetch.mockResolvedValueOnce(
          new Response(payload, {
            status: 400,
            headers: { "content-type": "application/json" },
          }),
        );
        await expect(webInvoke(command)).rejects.toMatchObject({
          name: "BackendError",
          errorCode: expectedCode,
        });
      }
    },
  );
});
