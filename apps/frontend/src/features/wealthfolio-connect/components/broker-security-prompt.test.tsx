import { QueryKeys } from "@/lib/query-keys";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BrokerReadinessResponse } from "../types";
import {
  BrokerSecurityLaunchPrompt,
  resetBrokerSecurityPromptLaunchState,
} from "./broker-security-prompt";

const mocks = vi.hoisted(() => ({
  getBrokerReadiness: vi.fn(),
  upgradeBrokerVault: vi.fn(),
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
  navigate: vi.fn(),
  connect: {
    isEnabled: true,
    isConnected: true,
    userInfo: { id: "user-1", team: { plan: "essentials", subscription_status: "active" } },
  },
}));

vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => mocks.connect,
}));

vi.mock("../services/broker-service", () => ({
  getBrokerReadiness: mocks.getBrokerReadiness,
  upgradeBrokerVault: mocks.upgradeBrokerVault,
}));

vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({
  toast: {
    success: mocks.toastSuccess,
    error: mocks.toastError,
  },
}));

vi.mock("react-router-dom", async () => {
  const actual = await vi.importActual<typeof import("react-router-dom")>("react-router-dom");
  return {
    ...actual,
    useNavigate: () => mocks.navigate,
  };
});

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

beforeEach(() => {
  resetBrokerSecurityPromptLaunchState();
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function renderPrompt(direction: "ltr" | "rtl" = "ltr") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <div dir={direction}>
          <BrokerSecurityLaunchPrompt />
        </div>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("BrokerSecurityLaunchPrompt", () => {
  it.each(["ltr", "rtl"] as const)(
    "shows soft upgrade prompt at most once per launch and respects Later (%s)",
    async (direction) => {
      const readiness: BrokerReadinessResponse = {
        readiness: {
          state: "recent_auth_required",
          reason: "vault_upgrade",
          mandatory: false,
        },
        status: null,
        hasLocalDeviceTrust: true,
        hasStagedTrustReset: false,
        silentUpgradeCompleted: false,
      };
      mocks.getBrokerReadiness.mockResolvedValue(readiness);

      const { unmount } = renderPrompt(direction);

      expect(await screen.findByTestId("broker-security-launch-prompt")).toBeInTheDocument();
      expect(screen.getByText("connect:security.upgradePromptTitle")).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "connect:security.later" }));
      await waitFor(() =>
        expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument(),
      );

      unmount();

      // Re-mounting within the same app launch stays quiet after choosing Later.
      renderPrompt(direction);
      await waitFor(() => expect(mocks.getBrokerReadiness).toHaveBeenCalledTimes(2));
      expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument();
    },
  );

  it("switches to mandatory cutoff copy when vault_v2_required is enforced", async () => {
    mocks.getBrokerReadiness.mockResolvedValue({
      readiness: {
        state: "upgrade_available",
        mandatory: true,
        active_connection_count: 1,
      },
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    mocks.upgradeBrokerVault.mockResolvedValueOnce({
      status: "upgraded",
      root_epoch: 1,
      revision: 2,
    });

    renderPrompt();

    expect(await screen.findByTestId("broker-security-launch-prompt")).toBeInTheDocument();
    expect(screen.getByText("connect:security.mandatoryTitle")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.upgradeSecurity" }));

    await waitFor(() => expect(mocks.upgradeBrokerVault).toHaveBeenCalledTimes(1));
  });

  it("cancels an in-flight v1 management readiness query and seeds v2 after silent upgrade", async () => {
    const upgraded: BrokerReadinessResponse = {
      readiness: {
        state: "ready",
        vault_schema_version: 2,
        current_root_epoch: 1,
        active_connection_count: 1,
      },
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: true,
    };
    mocks.getBrokerReadiness.mockResolvedValue(upgraded);

    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    // Simulate an in-flight non-silent management query that resolves late with stale v1 state.
    let resolveStaleV1!: (value: BrokerReadinessResponse) => void;
    const staleV1Promise = new Promise<BrokerReadinessResponse>((resolve) => {
      resolveStaleV1 = resolve;
    });
    const inFlightManagementFetch = client
      .fetchQuery({
        queryKey: [QueryKeys.BROKER_READINESS, false],
        queryFn: () => staleV1Promise,
      })
      .catch(() => undefined);

    client.setQueryData([QueryKeys.BROKER_CONNECTIONS], []);
    client.setQueryData([QueryKeys.BROKER_ACCOUNTS], []);

    render(
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <BrokerSecurityLaunchPrompt />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    await waitFor(() =>
      expect(mocks.toastSuccess).toHaveBeenCalledWith("connect:security.upgradeSuccess"),
    );

    // Resolve the stale in-flight v1 promise after the silent upgrade already won.
    resolveStaleV1({
      readiness: { state: "upgrade_available", mandatory: false, active_connection_count: 1 },
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    await inFlightManagementFetch;

    await waitFor(() =>
      expect(
        client.getQueryData<BrokerReadinessResponse>([QueryKeys.BROKER_READINESS, false]),
      ).toEqual({
        ...upgraded,
        silentUpgradeCompleted: false,
      }),
    );
    expect(client.getQueryState([QueryKeys.BROKER_CONNECTIONS])?.isInvalidated).toBe(true);
    expect(client.getQueryState([QueryKeys.BROKER_ACCOUNTS])?.isInvalidated).toBe(true);
    expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument();
  });
});
