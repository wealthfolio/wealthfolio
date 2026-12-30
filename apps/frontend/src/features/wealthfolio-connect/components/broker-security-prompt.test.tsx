import { QueryKeys } from "@/lib/query-keys";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BrokerReadinessResponse } from "../types";
import { brokerUi } from "../lib/broker-ui-state.fixture";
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
    postLoginSyncRequest: null as unknown,
    userInfo: {
      id: "user-1",
      team: { plan: "essentials", subscription_status: "active" },
    } as { id: string; team: { plan: string; subscription_status: string } } | null,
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
  mocks.connect.postLoginSyncRequest = null;
  mocks.connect.userInfo = {
    id: "user-1",
    team: { plan: "essentials", subscription_status: "active" },
  };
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
        uiState: brokerUi({
          connectAction: "sign_in_again",
          message: "sign_in_to_upgrade",
          launchPrompt: "optional",
        }),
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
      uiState: brokerUi({
        connectAction: "blocked",
        message: "upgrade",
        messageRequired: true,
        launchPrompt: "required",
      }),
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
      uiState: brokerUi(),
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
      uiState: brokerUi({ connectAction: "blocked", message: "upgrade", launchPrompt: "optional" }),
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

  it("keeps Later dismissal across transient null userInfo and holds prompt during post-login bootstrap", async () => {
    mocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        connectAction: "sign_in_again",
        message: "sign_in_to_upgrade",
        launchPrompt: "optional",
      }),
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    // Hold prompt while post-login bootstrap is active
    mocks.connect.postLoginSyncRequest = { id: "req-1", userId: "user-1" };
    const { rerender } = renderPrompt();
    await waitFor(() => expect(mocks.getBrokerReadiness).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument();

    // Release bootstrap -> prompt opens -> user dismisses with Later
    mocks.connect.postLoginSyncRequest = null;
    rerender(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <MemoryRouter>
          <BrokerSecurityLaunchPrompt />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(await screen.findByTestId("broker-security-launch-prompt")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:security.later" }));
    await waitFor(() =>
      expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument(),
    );

    // Transient offline refresh sets userInfo to null, then restores same user -> stays dismissed
    mocks.connect.userInfo = null;
    rerender(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <MemoryRouter>
          <BrokerSecurityLaunchPrompt />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    mocks.connect.userInfo = {
      id: "user-1",
      team: { plan: "essentials", subscription_status: "active" },
    };
    rerender(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <MemoryRouter>
          <BrokerSecurityLaunchPrompt />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument();

    // Switching to a different user resets dismissal automatically during render.
    mocks.connect.userInfo = {
      id: "user-2",
      team: { plan: "essentials", subscription_status: "active" },
    };
    rerender(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <MemoryRouter>
          <BrokerSecurityLaunchPrompt />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(await screen.findByTestId("broker-security-launch-prompt")).toBeInTheDocument();
  });

  it("does not show mandatory upgrade prompt for schema-0 users with stale auth", async () => {
    mocks.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({ connectAction: "sign_in_again" }),
      status: {
        connect_in: "app",
        vault_schema_version: 0,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 0,
        deletion_status: "none",
        recent_auth_valid: false,
        device: {
          trusted: true,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: 1,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderPrompt();
    await waitFor(() => expect(mocks.getBrokerReadiness).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("broker-security-launch-prompt")).not.toBeInTheDocument();
  });
});
