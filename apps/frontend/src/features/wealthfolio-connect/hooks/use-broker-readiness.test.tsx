import { QueryKeys } from "@/lib/query-keys";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BrokerReadinessResponse } from "../types";
import { brokerUi } from "../lib/broker-ui-state.fixture";
import {
  getBrokerUiState,
  useBrokerReadiness,
  useCreateBrokerPortal,
  useEmergencyDisconnectAll,
  useRemoveBrokerConnection,
  useUpdateBrokerAccountPreferences,
  useUpgradeBrokerVault,
} from "./use-broker-readiness";

const serviceMocks = vi.hoisted(() => ({
  getBrokerReadiness: vi.fn(),
  listBrokerConnections: vi.fn(),
  syncBrokerData: vi.fn(),
  upgradeBrokerVault: vi.fn(),
  createBrokerPortalUrl: vi.fn(),
  removeBrokerConnection: vi.fn(),
  updateBrokerAccountPreferences: vi.fn(),
  emergencyDisconnectAllBrokerages: vi.fn(),
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
  toastInfo: vi.fn(),
  isTauri: true,
}));

vi.mock("@/adapters", () => ({
  get isTauri() {
    return serviceMocks.isTauri;
  },
  openUrlInBrowser: vi.fn(),
}));

vi.mock("../services/broker-service", () => ({
  getBrokerReadiness: serviceMocks.getBrokerReadiness,
  listBrokerConnections: serviceMocks.listBrokerConnections,
  syncBrokerData: serviceMocks.syncBrokerData,
  upgradeBrokerVault: serviceMocks.upgradeBrokerVault,
  createBrokerPortalUrl: serviceMocks.createBrokerPortalUrl,
  removeBrokerConnection: serviceMocks.removeBrokerConnection,
  updateBrokerAccountPreferences: serviceMocks.updateBrokerAccountPreferences,
  emergencyDisconnectAllBrokerages: serviceMocks.emergencyDisconnectAllBrokerages,
}));

vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({
  toast: {
    success: serviceMocks.toastSuccess,
    error: serviceMocks.toastError,
    info: serviceMocks.toastInfo,
  },
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

function createWrapper() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
}

describe("getBrokerUiState", () => {
  it("offers nothing until Rust answered, and says so only when that failed", () => {
    expect(getBrokerUiState({})).toMatchObject({
      managedIn: "unknown",
      connectAction: "blocked",
      canManageConnections: false,
      message: "none",
    });
    expect(getBrokerUiState({ isError: true }).message).toBe("status_unavailable");
  });
});

describe("useBrokerReadiness", () => {
  it("polls readiness while deletion is pending/requested and stops once terminal", async () => {
    vi.useFakeTimers();
    const pendingResponse: BrokerReadinessResponse = {
      uiState: brokerUi({ connectAction: "blocked", message: "disconnecting" }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 0,
        deletion_status: "requested",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    };
    const confirmedResponse: BrokerReadinessResponse = {
      ...pendingResponse,
      uiState: brokerUi(),
      status: {
        ...pendingResponse.status!,
        deletion_status: "confirmed",
      },
    };

    serviceMocks.getBrokerReadiness
      .mockResolvedValueOnce(pendingResponse)
      .mockResolvedValueOnce(confirmedResponse);

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData([QueryKeys.BROKER_CONNECTIONS], [{ id: "stale-conn" }]);
    client.setQueryData([QueryKeys.BROKER_ACCOUNTS], [{ id: "stale-acct" }]);
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );

    const { result } = renderHook(() => useBrokerReadiness(), { wrapper });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(serviceMocks.getBrokerReadiness).toHaveBeenCalledTimes(1);
    expect(result.current.data?.status?.deletion_status).toBe("requested");
    expect(client.getQueryState([QueryKeys.BROKER_CONNECTIONS])?.isInvalidated).toBe(false);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(serviceMocks.getBrokerReadiness).toHaveBeenCalledTimes(2);
    expect(result.current.data?.status?.deletion_status).toBe("confirmed");
    expect(client.getQueryState([QueryKeys.BROKER_CONNECTIONS])?.isInvalidated).toBe(true);
    expect(client.getQueryState([QueryKeys.BROKER_ACCOUNTS])?.isInvalidated).toBe(true);

    // Once terminal ("confirmed"), polling stops.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(serviceMocks.getBrokerReadiness).toHaveBeenCalledTimes(2);
  });

  it("refreshes brokerages on return from the portal after its page was left, for 5 minutes", async () => {
    vi.useFakeTimers();
    serviceMocks.createBrokerPortalUrl.mockResolvedValueOnce({
      redirectUrl: "https://portal.test",
    });
    const client = new QueryClient();
    const invalidate = vi.spyOn(client, "invalidateQueries");
    const { result, unmount } = renderHook(() => useCreateBrokerPortal(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });
    await act(async () => {
      await result.current.mutateAsync(undefined);
    });
    unmount();

    window.dispatchEvent(new Event("focus"));
    expect(invalidate).toHaveBeenCalledWith({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });

    invalidate.mockClear();
    vi.advanceTimersByTime(5 * 60 * 1000);
    window.dispatchEvent(new Event("focus"));
    expect(invalidate).not.toHaveBeenCalled();
  });

  it("defers operationId generation to Rust instead of emitting non-UUID fallbacks", async () => {
    serviceMocks.upgradeBrokerVault.mockResolvedValueOnce({
      status: "upgraded",
      root_epoch: 1,
      revision: 2,
    });
    serviceMocks.removeBrokerConnection.mockResolvedValueOnce({
      success: true,
      authorizationId: "auth-1",
    });
    serviceMocks.updateBrokerAccountPreferences.mockResolvedValueOnce({
      accountId: "acct-1",
      authorizationId: "auth-1",
      syncEnabled: false,
    });
    serviceMocks.emergencyDisconnectAllBrokerages.mockResolvedValueOnce({
      success: true,
      deletionStatus: "requested",
    });

    const wrapper = createWrapper();
    const { result: upgrade } = renderHook(() => useUpgradeBrokerVault(), { wrapper });
    const { result: remove } = renderHook(() => useRemoveBrokerConnection(), { wrapper });
    const { result: prefs } = renderHook(() => useUpdateBrokerAccountPreferences(), { wrapper });
    const { result: disconnect } = renderHook(() => useEmergencyDisconnectAll(), { wrapper });

    await act(async () => {
      await upgrade.current.mutateAsync(undefined);
      await remove.current.mutateAsync({ authorizationId: "auth-1" });
      await prefs.current.mutateAsync({
        accountId: "acct-1",
        authorizationId: "auth-1",
        syncEnabled: false,
      });
      await disconnect.current.mutateAsync(undefined);
    });

    expect(serviceMocks.upgradeBrokerVault).toHaveBeenCalledWith(undefined);
    expect(serviceMocks.removeBrokerConnection).toHaveBeenCalledWith("auth-1", undefined);
    expect(serviceMocks.updateBrokerAccountPreferences).toHaveBeenCalledWith(
      "acct-1",
      "auth-1",
      false,
      undefined,
    );
    expect(serviceMocks.emergencyDisconnectAllBrokerages).toHaveBeenCalledWith(undefined);
  });

  it("removes cached remote broker connections and accounts when the device loses trust", async () => {
    serviceMocks.getBrokerReadiness.mockResolvedValueOnce({
      uiState: brokerUi({
        managedIn: "app",
        connectAction: "blocked",
        canManageConnections: false,
        message: "device_revoked",
        messageRequired: true,
      }),
      status: null,
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData([QueryKeys.BROKER_CONNECTIONS], [{ id: "stale-conn" }]);
    client.setQueryData([QueryKeys.BROKER_ACCOUNTS], [{ id: "stale-acct" }]);
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );

    renderHook(() => useBrokerReadiness(), { wrapper });

    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(client.getQueryData([QueryKeys.BROKER_CONNECTIONS])).toBeUndefined();
    expect(client.getQueryData([QueryKeys.BROKER_ACCOUNTS])).toBeUndefined();
  });

  it("triggers one automatic broker import when returning from portal with a newly linked connection", async () => {
    vi.useFakeTimers();
    serviceMocks.createBrokerPortalUrl.mockResolvedValueOnce({
      redirectUrl: "https://portal.test",
    });
    serviceMocks.listBrokerConnections
      .mockResolvedValueOnce([{ id: "auth-existing", disabled: false }])
      .mockResolvedValueOnce([
        { id: "auth-existing", disabled: false },
        { id: "auth-new", disabled: false },
      ])
      .mockResolvedValueOnce([
        { id: "auth-existing", disabled: false },
        { id: "auth-new", disabled: false },
      ])
      .mockResolvedValueOnce([
        { id: "auth-existing", disabled: false },
        { id: "auth-new", disabled: false },
      ]);
    serviceMocks.syncBrokerData
      .mockRejectedValueOnce(new Error("409 Sync already running"))
      .mockResolvedValueOnce(undefined);

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData([QueryKeys.BROKER_CONNECTIONS], [{ id: "auth-existing", disabled: false }]);

    const { result } = renderHook(() => useCreateBrokerPortal(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });

    await act(async () => {
      await result.current.mutateAsync(undefined);
    });

    // Return with no new connection (user switched back early / cancelled) -> no auto-import.
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(serviceMocks.syncBrokerData).not.toHaveBeenCalled();

    // Return after linking a new connection, but backend rejects (e.g. 409) -> baseline stays unprocessed.
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(serviceMocks.syncBrokerData).toHaveBeenCalledTimes(1);

    // Next focus retries and succeeds.
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(serviceMocks.syncBrokerData).toHaveBeenCalledTimes(2);

    // Subsequent focus after acceptance does not trigger a duplicate import.
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(serviceMocks.syncBrokerData).toHaveBeenCalledTimes(2);
  });

  it("shows Web portal fallback toast only when the app tab keeps focus (popup blocked)", async () => {
    vi.useFakeTimers();
    serviceMocks.isTauri = false;
    serviceMocks.createBrokerPortalUrl
      .mockResolvedValueOnce({ redirectUrl: "https://portal.test/1" })
      .mockResolvedValueOnce({ redirectUrl: "https://portal.test/2" });

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => useCreateBrokerPortal(), { wrapper });

    const hasFocusSpy = vi.spyOn(document, "hasFocus");
    try {
      // Tab lost focus (popup opened cleanly) -> no fallback toast.
      hasFocusSpy.mockReturnValue(false);
      await act(async () => {
        await result.current.mutateAsync(undefined);
        await vi.advanceTimersByTimeAsync(600);
      });
      expect(serviceMocks.toastInfo).not.toHaveBeenCalled();

      // Tab kept focus (popup blocked) -> fallback toast shown.
      hasFocusSpy.mockReturnValue(true);
      await act(async () => {
        await result.current.mutateAsync(undefined);
        await vi.advanceTimersByTimeAsync(600);
      });
      expect(serviceMocks.toastInfo).toHaveBeenCalledTimes(1);
    } finally {
      hasFocusSpy.mockRestore();
      serviceMocks.isTauri = true;
    }
  });
});
