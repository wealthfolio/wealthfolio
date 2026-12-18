import { act, render, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const runtimeMocks = vi.hoisted(() => ({
  rawInvoke: vi.fn(),
  profileFetch: vi.fn(),
  mode: "tauri" as "tauri" | "web",
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: runtimeMocks.rawInvoke,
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
  profileFetch: runtimeMocks.profileFetch,
}));

vi.mock("@/lib/auth-token", () => ({
  notifyUnauthorized: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import { tauriInvoke } from "../../../adapters/tauri/core";
import { invoke as webInvoke } from "../../../adapters/web/core";

function callAdapter<T>(command: string, payload?: Record<string, unknown>): Promise<T> {
  return runtimeMocks.mode === "tauri"
    ? tauriInvoke<T>(command, payload)
    : webInvoke<T>(command, payload);
}

vi.mock("@/adapters", () => ({
  isWeb: false,
  isTauri: true,
  logger: {
    info: vi.fn(),
    error: vi.fn(),
    warn: vi.fn(),
    debug: vi.fn(),
    trace: vi.fn(),
  },
  startPairingSession: () => callAdapter("start_pairing_session"),
  pollPairingSession: (handleId: string) => callAdapter("poll_pairing_session", { handleId }),
  cancelPairingSession: (handleId: string) => callAdapter("cancel_pairing_session", { handleId }),
  completePairingWithTransfer: (handleId: string) =>
    callAdapter("complete_pairing_with_transfer", { handleId }),
  claimPairingSession: (code: string) => callAdapter("claim_pairing_session", { code }),
  pollPairingKeys: (handleId: string) => callAdapter("poll_pairing_keys", { handleId }),
  beginPairingRestore: (handleId: string) =>
    callAdapter("device_sync_begin_pairing_restore", { handleId }),
  getDeviceSyncRestore: vi.fn().mockResolvedValue(null),
  startDeviceSyncRestore: vi.fn(),
  approveDeviceSyncRestore: vi.fn(),
  retryDeviceSyncRestore: vi.fn(),
  cancelDeviceSyncRestore: vi.fn(),
  listenDeviceSyncRestore: vi.fn().mockResolvedValue(async () => {}),
}));

import { AddDeviceWizard } from "../components/pairing-flow";
import { usePairingClaimer } from "./use-pairing-claimer";
import { usePairingIssuer } from "./use-pairing-issuer";

function createWrapper(strict = false) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
    },
  });

  return function Wrapper({ children }: { children: ReactNode }) {
    const content = <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
    return strict ? <StrictMode>{content}</StrictMode> : content;
  };
}

describe("pairing real-service & adapter integration regressions", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    runtimeMocks.mode = "tauri";
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("AddDeviceWizard under React Strict Mode creates once, never cancels, and starts polling", async () => {
    runtimeMocks.rawInvoke.mockImplementation(async (command: string) => {
      if (command === "start_pairing_session") {
        return {
          handleId: "strict-handle-1",
          pairingId: "pair-strict",
          code: "ABC234",
          keyVersion: 2,
          expiresAt: new Date(Date.now() + 600_000).toISOString(),
          requireSas: true,
        };
      }
      if (command === "poll_pairing_session") {
        return { status: "open", claimed: false, claimerDeviceId: null, sas: null };
      }
      return { success: true };
    });

    const Wrapper = createWrapper(true);
    const { unmount } = render(
      <Wrapper>
        <AddDeviceWizard onComplete={vi.fn()} onCancel={vi.fn()} />
      </Wrapper>,
    );

    await waitFor(() => {
      expect(runtimeMocks.rawInvoke).toHaveBeenCalledWith(
        "poll_pairing_session",
        expect.objectContaining({ handleId: "strict-handle-1" }),
      );
    });

    const startCalls = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "start_pairing_session",
    );
    const cancelCalls = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "cancel_pairing_session",
    );
    expect(startCalls).toHaveLength(1);
    expect(cancelCalls).toHaveLength(0);
    unmount();
  });

  it.each(["tauri", "web"] as const)(
    "%s adapter preserves SYNC_IDENTITY_CHANGED through SyncService even when Cloud still reports approved",
    async (mode) => {
      runtimeMocks.mode = mode;

      if (mode === "tauri") {
        runtimeMocks.rawInvoke.mockImplementation(async (command: string) => {
          if (command === "start_pairing_session") {
            return {
              handleId: "issuer-handle-1",
              pairingId: "pair-1",
              code: "XYZ789",
              keyVersion: 2,
              expiresAt: new Date(Date.now() + 600_000).toISOString(),
              requireSas: true,
            };
          }
          if (command === "poll_pairing_session") {
            return {
              status: "approved",
              claimed: true,
              claimerDeviceId: "claimer-1",
              sas: "654321",
            };
          }
          if (command === "complete_pairing_with_transfer") {
            const rawRustError: unknown =
              "SYNC_IDENTITY_CHANGED: Device enrollment changed. Start sync setup again.";
            return new Promise((_, reject) => {
              // Tauri's invoke rejects with raw Rust String errors, not Error instances.
              // oxlint-disable-next-line typescript/prefer-promise-reject-errors
              reject(rawRustError);
            });
          }
          return { success: true };
        });
      } else {
        runtimeMocks.profileFetch.mockImplementation(async (url: string) => {
          if (url.endsWith("/sync/pairing/start")) {
            return new Response(
              JSON.stringify({
                handleId: "issuer-handle-1",
                pairingId: "pair-1",
                code: "XYZ789",
                keyVersion: 2,
                expiresAt: new Date(Date.now() + 600_000).toISOString(),
                requireSas: true,
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            );
          }
          if (url.endsWith("/sync/pairing/poll")) {
            return new Response(
              JSON.stringify({
                status: "approved",
                claimed: true,
                claimerDeviceId: "claimer-1",
                sas: "654321",
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            );
          }
          if (url.endsWith("/sync/pairing/complete-with-transfer")) {
            return new Response(
              JSON.stringify({
                errorCode: "SYNC_IDENTITY_CHANGED",
                message: "Device enrollment changed. Start sync setup again.",
              }),
              { status: 400, headers: { "content-type": "application/json" } },
            );
          }
          return new Response(JSON.stringify({ success: true }), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        });
      }

      const { result } = renderHook(() => usePairingIssuer(), {
        wrapper: createWrapper(false),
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
      expect(result.current.step).toBe("idle");

      if (mode === "tauri") {
        const completeCalls = runtimeMocks.rawInvoke.mock.calls.filter(
          ([cmd]) => cmd === "complete_pairing_with_transfer",
        );
        expect(completeCalls).toHaveLength(1);
      } else {
        const completeCalls = runtimeMocks.profileFetch.mock.calls.filter(([url]) =>
          String(url).endsWith("/sync/pairing/complete-with-transfer"),
        );
        expect(completeCalls).toHaveLength(1);
      }
    },
  );

  it("issuer and claimer stop polling immediately after a cancelled response from SyncService", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    runtimeMocks.rawInvoke.mockImplementation(async (command: string) => {
      if (command === "start_pairing_session") {
        return {
          handleId: "issuer-cancel-handle",
          pairingId: "pair-1",
          code: "ABC234",
          keyVersion: 2,
          expiresAt: new Date(Date.now() + 600_000).toISOString(),
          requireSas: true,
        };
      }
      if (command === "claim_pairing_session") {
        return {
          handleId: "claimer-cancel-handle",
          pairingId: "pair-1",
          sas: "123456",
          e2eeKeyVersion: 2,
          requireSas: true,
          expiresAt: new Date(Date.now() + 600_000).toISOString(),
        };
      }
      if (command === "poll_pairing_session") {
        return { status: "cancelled", claimed: false, claimerDeviceId: null, sas: null };
      }
      if (command === "poll_pairing_keys") {
        return { received: false, status: "cancelled", keyVersion: null };
      }
      return { success: true };
    });

    const issuer = renderHook(() => usePairingIssuer(), { wrapper: createWrapper(false) });
    const claimer = renderHook(() => usePairingClaimer(), { wrapper: createWrapper(false) });

    await act(async () => {
      await issuer.result.current.startPairing();
      await claimer.result.current.submitCode("ABC234");
    });

    await waitFor(() => expect(issuer.result.current.step).toBe("error"));
    await waitFor(() => expect(claimer.result.current.step).toBe("error"));

    const issuerPollsBefore = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "poll_pairing_session",
    ).length;
    const claimerPollsBefore = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "poll_pairing_keys",
    ).length;
    expect(issuerPollsBefore).toBe(1);
    expect(claimerPollsBefore).toBe(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });

    const issuerPollsAfter = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "poll_pairing_session",
    ).length;
    const claimerPollsAfter = runtimeMocks.rawInvoke.mock.calls.filter(
      ([cmd]) => cmd === "poll_pairing_keys",
    ).length;
    expect(issuerPollsAfter).toBe(1);
    expect(claimerPollsAfter).toBe(1);

    issuer.unmount();
    claimer.unmount();
  });
});
