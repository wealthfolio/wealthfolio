import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { brokerUi } from "../lib/broker-ui-state.fixture";
import { ConnectedView } from "./connected-view";

const sync = vi.hoisted(() => ({
  trigger: vi.fn(),
  error: vi.fn(),
  success: vi.fn(),
  info: vi.fn(),
  loading: vi.fn(),
  enableDeviceSync: vi.fn(),
  bindDeviceSigningKey: vi.fn(),
  openUrlInBrowser: vi.fn(),
  getBrokerReadiness: vi.fn(),
  createBrokerPortalUrl: vi.fn(),
  removeBrokerConnection: vi.fn(),
  updateBrokerAccountPreferences: vi.fn(),
  emergencyDisconnectAllBrokerages: vi.fn(),
  listBrokerAccounts: vi.fn(),
  listBrokerConnections: vi.fn(),
  listBrokerRelinkCandidates: vi.fn(),
}));
vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({
  toast: { error: sync.error, success: sync.success, info: sync.info, loading: sync.loading },
}));
vi.mock("i18next", () => ({ default: { t: (key: string) => key } }));

const context = vi.hoisted(() => ({
  user: { email: "user@example.com" },
  session: { access_token: "test" },
  userInfo: null as unknown,
  signOut: vi.fn(),
  clearError: vi.fn(),
  refetchUserInfo: vi.fn(),
  isLoading: false,
  isLoadingUserInfo: false,
  isUserInfoRateLimited: false,
  error: null as string | null,
}));
vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => context,
}));
vi.mock("@/pages/settings/exports/cloud-backup-card", () => ({
  CloudBackupSummary: () => <div data-testid="cloud-backups" />,
}));
vi.mock("./subscription-plans", () => ({
  SubscriptionPlans: ({ isRefreshing }: { isRefreshing?: boolean }) => (
    <button data-testid="pricing" disabled={isRefreshing}>
      Refresh
    </button>
  ),
}));
vi.mock("@/features/devices-sync", () => ({
  DeviceSyncSection: () => <div data-testid="device-sync" />,
}));
vi.mock("@/features/household-sharing", () => ({
  HouseholdSharingSummaryCard: () => <div data-testid="household-sharing-summary" />,
}));
vi.mock("@/adapters", () => ({
  isTauri: true,
  openUrlInBrowser: sync.openUrlInBrowser,
  enableDeviceSync: sync.enableDeviceSync,
  bindDeviceSigningKey: sync.bindDeviceSigningKey,
}));
vi.mock("../services/broker-service", () => ({
  listBrokerAccounts: sync.listBrokerAccounts,
  listBrokerConnections: sync.listBrokerConnections,
  listBrokerRelinkCandidates: sync.listBrokerRelinkCandidates,
  syncBrokerData: sync.trigger,
  getBrokerReadiness: sync.getBrokerReadiness,
  upgradeBrokerVault: vi.fn(),
  createBrokerPortalUrl: sync.createBrokerPortalUrl,
  removeBrokerConnection: sync.removeBrokerConnection,
  updateBrokerAccountPreferences: sync.updateBrokerAccountPreferences,
  emergencyDisconnectAllBrokerages: sync.emergencyDisconnectAllBrokerages,
}));
vi.mock("@wealthfolio/ui", () => ({
  buttonVariants: () => "",
  useDateFormatting: () => ({ dateFormat: "yyyy-MM-dd" }),
  Spinner: () => <span data-testid="spinner" />,
  Icons: {
    ShieldCheck: () => null,
    ShieldAlert: () => null,
    AlertCircle: () => null,
    AlertTriangle: () => null,
    RefreshCw: () => null,
  },
  ActionConfirm: ({
    button,
    handleConfirm,
  }: {
    button: React.ReactNode;
    handleConfirm?: () => void;
  }) => <span onClick={() => handleConfirm?.()}>{button}</span>,
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: { error?: string }) =>
      key === "connect:sync.startFailed" ? `Start failed: ${options?.error}` : key,
  }),
  Trans: () => null,
}));

afterEach(() => {
  cleanup();
  context.error = null;
  context.isLoadingUserInfo = false;
  context.isUserInfoRateLimited = false;
  vi.clearAllMocks();
});

function setDefaultBrokerMocks() {
  sync.listBrokerAccounts.mockResolvedValue([]);
  sync.listBrokerConnections.mockResolvedValue([]);
  sync.listBrokerRelinkCandidates.mockResolvedValue([]);
  sync.getBrokerReadiness.mockResolvedValue({
    uiState: brokerUi({ managedIn: "website" }),
    status: {
      connect_in: "website",
      vault_schema_version: 1,
      vault_v2_enabled: false,
      vault_v2_required: false,
      upgrade_eligible: false,
      current_root_epoch: 0,
      e2ee_enabled: false,
      trusted_device_count: 0,
      broker_plan_active: true,
      active_connection_count: 0,
      deletion_status: "none",
      recent_auth_valid: true,
      device: null,
      destructive_reset_confirmation: null,
    },
    hasLocalDeviceTrust: false,
    hasStagedTrustReset: false,
    silentUpgradeCompleted: false,
  });
}

function renderView(direction: "ltr" | "rtl" = "ltr") {
  if (!sync.listBrokerAccounts.getMockImplementation()) {
    setDefaultBrokerMocks();
  } else if (!sync.listBrokerRelinkCandidates.getMockImplementation()) {
    sync.listBrokerRelinkCandidates.mockResolvedValue([]);
  }
  render(
    <MemoryRouter>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <div dir={direction}>
          <ConnectedView />
        </div>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

describe("authenticated subscription view", () => {
  it.each(["ltr", "rtl"] as const)(
    "uses translated plan-denial errors for the Connect page Sync button (%s)",
    async (direction) => {
      context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
      sync.listBrokerConnections.mockResolvedValue([
        {
          id: "auth-sync",
          status: "connected",
          disabled: false,
          brokerage: { display_name: "Questrade" },
        },
      ]);
      sync.listBrokerAccounts.mockResolvedValue([]);
      sync.trigger.mockRejectedValueOnce(
        "API error 403: PLAN_UPGRADE_REQUIRED: Denied (requestId=synthetic)",
      );
      renderView(direction);
      const button = await screen.findByRole("button", { name: "connect:sync.syncNow" });
      await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(button);
      await waitFor(() =>
        expect(sync.error).toHaveBeenCalledWith("Start failed: connect:upgrade.title"),
      );
      expect(sync.loading).not.toHaveBeenCalled();
    },
  );

  it.each([null, "canceled", "unpaid", "incomplete", "paused", "unknown"])(
    "shows pricing and preserves the session for status %s",
    (status) => {
      context.userInfo = { team: { subscription_status: status } };
      renderView();
      expect(screen.getByTestId("pricing")).toBeTruthy();
      expect(screen.getByText("connect:subscription.syncPausedDescription")).toBeTruthy();
      expect(screen.queryByTestId("device-sync")).toBeNull();
      expect(context.signOut).not.toHaveBeenCalled();
    },
  );

  it("shows pricing when the user has no team", () => {
    context.userInfo = { team: null };
    renderView();
    expect(screen.getByTestId("pricing")).toBeTruthy();
    expect(screen.getByText("connect:subscription.syncPausedDescription")).toBeTruthy();
  });

  it("shows retry instead of pricing when subscription lookup fails", () => {
    context.userInfo = null;
    context.error = "Service unavailable";
    renderView();
    expect(screen.getByText("connect:serviceUnavailable.tryAgain")).toBeTruthy();
    expect(screen.queryByTestId("pricing")).toBeNull();
    expect(screen.queryByText("connect:subscription.syncPausedTitle")).toBeNull();
    expect(context.signOut).not.toHaveBeenCalled();
  });
  it.each(["ltr", "rtl"] as const)(
    "keeps first-load cooldown visible and disables Retry until expiry (%s)",
    (direction) => {
      context.userInfo = null;
      context.error = "API error 429: Too many requests";
      context.isUserInfoRateLimited = true;
      renderView(direction);
      const retry = screen.getByRole("button", { name: "connect:serviceUnavailable.retrying" });
      expect((retry as HTMLButtonElement).disabled).toBe(true);
      fireEvent.click(retry);
      expect(context.refetchUserInfo).not.toHaveBeenCalled();
      expect(context.clearError).not.toHaveBeenCalled();
      expect(screen.getByText("connect:serviceUnavailable.description")).toBeTruthy();
    },
  );

  it("keeps the error card visible while local reconciliation is pending", () => {
    context.userInfo = null;
    context.error = "API error 429: Too many requests";
    context.isLoadingUserInfo = true;
    renderView();
    expect(screen.getByText("connect:serviceUnavailable.retrying")).toBeTruthy();
    expect(screen.getByText("connect:serviceUnavailable.description")).toBeTruthy();
  });

  it("Retry leaves the error in place until the provider refreshes it", async () => {
    context.userInfo = null;
    context.error = "Service unavailable";
    renderView();
    fireEvent.click(screen.getByText("connect:serviceUnavailable.tryAgain"));
    await waitFor(() => expect(context.refetchUserInfo).toHaveBeenCalledTimes(1));
    expect(context.clearError).not.toHaveBeenCalled();
  });

  it.each(["ltr", "rtl"] as const)(
    "disables the subscription refresh during cooldown (%s)",
    (direction) => {
      context.userInfo = { team: { subscription_status: "canceled" } };
      context.isUserInfoRateLimited = true;
      renderView(direction);
      expect((screen.getByTestId("pricing") as HTMLButtonElement).disabled).toBe(true);
    },
  );

  it.each(["active", "trialing", "past_due"])(
    "does not show subscription pause for %s",
    (status) => {
      context.userInfo = { team: { plan: "basic", subscription_status: status } };
      renderView();
      expect(screen.queryByText("connect:subscription.syncPausedTitle")).toBeNull();
      expect(screen.queryByTestId("pricing")).toBeNull();
    },
  );

  it.each(["ltr", "rtl"] as const)(
    "supports in-app Connect, Reconnect, Disconnect, and sync_enabled toggle when Vault v2 is active (%s)",
    async (direction) => {
      context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
      sync.listBrokerConnections.mockResolvedValue([
        {
          id: "auth-1",
          status: "connected",
          disabled: false,
          brokerage: { display_name: "Questrade" },
        },
      ]);
      sync.listBrokerAccounts.mockResolvedValue([
        {
          id: "acct-1",
          name: "TFSA",
          institution_name: "Questrade",
          brokerage_authorization: "auth-1",
          is_paper: false,
          sync_enabled: true,
          shared_with_household: false,
          owner: { is_own_account: true },
        },
      ]);
      sync.getBrokerReadiness.mockResolvedValue({
        uiState: brokerUi(),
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
          active_connection_count: 1,
          deletion_status: "none",
          recent_auth_valid: true,
          device: {
            trusted: true,
            signing_key_bound: true,
            signing_key_id: "key-1",
            trusted_key_version: 1,
          },
          destructive_reset_confirmation: null,
        },
        hasLocalDeviceTrust: true,
        hasStagedTrustReset: false,
        silentUpgradeCompleted: false,
      });
      sync.createBrokerPortalUrl.mockResolvedValue({
        redirectUrl: "https://app.snaptrade.com/portal/session",
      });
      sync.removeBrokerConnection.mockResolvedValue({
        success: true,
        authorizationId: "auth-1",
      });
      sync.updateBrokerAccountPreferences.mockResolvedValue({
        accountId: "acct-1",
        authorizationId: "auth-1",
        syncEnabled: false,
      });

      renderView(direction);
      const user = userEvent.setup();

      // Healthy connected brokerage hides Reconnect/Disconnect inside its row overflow menu.
      expect(screen.queryByRole("button", { name: "connect:connections.reconnect" })).toBeNull();
      const optionsTrigger = await screen.findByTestId("connection-options-auth-1");
      await user.click(optionsTrigger);
      await user.click(
        await screen.findByRole("menuitem", { name: "connect:connections.reconnect" }),
      );
      await waitFor(() =>
        expect(sync.createBrokerPortalUrl).toHaveBeenCalledWith({
          reconnectAuthorizationId: "auth-1",
        }),
      );
      expect(sync.openUrlInBrowser).toHaveBeenCalledWith(
        "https://app.snaptrade.com/portal/session",
      );

      const toggle = await screen.findByRole("switch", { name: "connect:accounts.toggleSync" });
      fireEvent.click(toggle);
      await waitFor(() =>
        expect(sync.updateBrokerAccountPreferences).toHaveBeenCalledWith(
          "acct-1",
          "auth-1",
          false,
          undefined,
        ),
      );

      await user.click(screen.getByTestId("connection-options-auth-1"));
      await user.click(
        await screen.findByRole("menuitem", { name: "connect:connections.disconnect" }),
      );
      const confirmDialog = await screen.findByTestId("disconnect-connection-dialog");
      fireEvent.click(
        within(confirmDialog).getByRole("button", { name: "connect:connections.disconnect" }),
      );
      await waitFor(() =>
        expect(sync.removeBrokerConnection).toHaveBeenCalledWith("auth-1", undefined),
      );
    },
  );

  it("shows Reconnect inline when a brokerage connection is disconnected", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([
      {
        id: "auth-broken",
        status: "disconnected",
        disabled: true,
        brokerage: { display_name: "Wealthsimple" },
      },
    ]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi(),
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
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: true,
          signing_key_bound: true,
          signing_key_id: "key-1",
          trusted_key_version: 1,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    sync.createBrokerPortalUrl.mockResolvedValue({
      redirectUrl: "https://app.snaptrade.com/portal/reconnect",
    });

    renderView();

    const reconnectButton = await screen.findByRole("button", {
      name: "connect:connections.reconnect",
    });
    fireEvent.click(reconnectButton);
    await waitFor(() =>
      expect(sync.createBrokerPortalUrl).toHaveBeenCalledWith({
        reconnectAuthorizationId: "auth-broken",
      }),
    );
  });

  it("enrolls trust-only (portfolioSyncEnabled: false) before opening Connect portal for new v2 users even when trust_required is mandatory", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({ connectAction: "set_up_trust" }),
      status: {
        connect_in: "app",
        vault_schema_version: 0,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 0,
        e2ee_enabled: false,
        trusted_device_count: 0,
        broker_plan_active: true,
        active_connection_count: 0,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    sync.enableDeviceSync.mockResolvedValue({
      deviceId: "dev-1",
      state: "READY",
      keyVersion: 1,
      serverKeyVersion: 1,
      needsPairing: false,
      trustedDevices: [],
    });
    sync.createBrokerPortalUrl.mockResolvedValue({
      redirectUrl: "https://app.snaptrade.com/portal/new",
    });

    renderView();

    const connectButton = await screen.findByRole("button", {
      name: "connect:connections.connectBroker",
    });
    expect(connectButton).not.toBeDisabled();
    fireEvent.click(connectButton);

    await waitFor(() =>
      expect(sync.enableDeviceSync).toHaveBeenCalledWith({ portfolioSyncEnabled: false }),
    );
    await waitFor(() => expect(sync.createBrokerPortalUrl).toHaveBeenCalledWith(undefined));
  });

  it("keeps Emergency Disconnect accessible even when subscription has expired", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "canceled" } };
    sync.listBrokerConnections.mockResolvedValue([]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi(),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: false,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    sync.emergencyDisconnectAllBrokerages.mockResolvedValue({
      success: true,
      deletionStatus: "requested",
    });

    renderView();

    expect(await screen.findByTestId("emergency-disconnect-card")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "connect:emergencyDisconnect.button" }));
    await waitFor(() =>
      expect(sync.emergencyDisconnectAllBrokerages).toHaveBeenCalledWith(undefined),
    );
  });

  it("keeps legacy portal links for un-upgraded v1 users during soft rollout while showing upgrade banner", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([
      {
        id: "auth-v1",
        status: "connected",
        disabled: false,
        brokerage: { display_name: "Questrade" },
      },
    ]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "website",
        connectAction: "blocked",
        message: "upgrade",
        launchPrompt: "optional",
      }),
      status: {
        connect_in: "website",
        vault_schema_version: 1,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: true,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-upgrade-soft-banner")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "connect:connections.disconnect" })).toBeNull();
    expect(screen.getByText("connect:connections.manage")).toBeInTheDocument();
  });

  it("hides legacy portal links and gates actions for un-upgraded v1 users under mandatory cutoff", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([
      {
        id: "auth-v1",
        status: "connected",
        disabled: false,
        brokerage: { display_name: "Questrade" },
      },
    ]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        connectAction: "blocked",
        message: "upgrade",
        messageRequired: true,
        launchPrompt: "required",
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 1,
        vault_v2_enabled: true,
        vault_v2_required: true,
        upgrade_eligible: true,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-upgrade-mandatory-banner")).toBeInTheDocument();
    expect(screen.queryByText("connect:connections.manage")).toBeNull();
    expect(screen.queryByText("connect:accounts.manage")).toBeNull();
    expect(screen.queryByRole("button", { name: "connect:connections.connectBroker" })).toBeNull();
    expect(screen.queryByRole("button", { name: "connect:connections.reconnect" })).toBeNull();
    expect(screen.queryByRole("button", { name: "connect:connections.disconnect" })).toBeNull();
    expect(screen.queryByText("connect:accounts.title")).toBeNull();
    expect(screen.queryByTestId("emergency-disconnect-card")).toBeNull();
    expect(screen.getByTestId("broker-connections-options-trigger")).toBeInTheDocument();
  });

  it("binds signing key directly when an already-trusted legacy device has fresh auth", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "website",
        connectAction: "set_up_trust",
        message: "set_up_trust",
        launchPrompt: "optional",
      }),
      status: {
        connect_in: "website",
        vault_schema_version: 1,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: true,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: true,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: 1,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });
    sync.bindDeviceSigningKey.mockResolvedValue({ keyId: "key-new", alreadyBound: false });

    renderView();

    const trustButton = await screen.findByRole("button", {
      name: "connect:security.setUpTrust",
    });
    fireEvent.click(trustButton);
    await waitFor(() => expect(sync.bindDeviceSigningKey).toHaveBeenCalledTimes(1));
    expect(sync.enableDeviceSync).not.toHaveBeenCalled();
  });

  it("hides the duplicate setup button inside Brokerages when DeviceSyncSection is shown above for an untrusted device", async () => {
    setDefaultBrokerMocks();
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        connectAction: "set_up_trust",
        canManageConnections: false,
        message: "set_up_trust",
        messageRequired: true,
        launchPrompt: "none",
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: true,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-trust-soft-banner")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "connect:security.setUpTrust" })).toBeNull();
  });

  it("does not expose legacy portal links when readiness check fails with status null", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([]);
    sync.listBrokerAccounts.mockResolvedValue([]);
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "unknown",
        connectAction: "blocked",
        message: "status_unavailable",
        needsAttention: false,
      }),
      status: null,
      hasLocalDeviceTrust: true,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    await waitFor(() => expect(sync.getBrokerReadiness).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("connect:connections.manage")).toBeNull();
    expect(screen.queryByText("connect:accounts.manage")).toBeNull();

    // Refreshing connections also refetches broker readiness so recovery restores actions.
    const refreshButton = screen.getByRole("button", { name: "common:refresh" });
    await waitFor(() => expect(refreshButton).not.toBeDisabled());
    fireEvent.click(refreshButton);
    await waitFor(() => expect(sync.getBrokerReadiness).toHaveBeenCalledTimes(2));
  });

  it("skips broker inventory queries for brand-new v2 users before device trust is set up", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "app",
        connectAction: "set_up_trust",
        canManageConnections: false,
        message: "none",
        needsAttention: false,
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 0,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 0,
        e2ee_enabled: false,
        trusted_device_count: 0,
        broker_plan_active: true,
        active_connection_count: 0,
        deletion_status: "none",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    await waitFor(() => expect(sync.getBrokerReadiness).toHaveBeenCalledTimes(1));
    expect(sync.listBrokerConnections).not.toHaveBeenCalled();
    expect(sync.listBrokerAccounts).not.toHaveBeenCalled();
  });

  it("hides stale connections and accounts on device_revoked and surfaces repair action plus overflow disconnect", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "app",
        connectAction: "blocked",
        canManageConnections: false,
        message: "device_revoked",
        messageRequired: true,
      }),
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
        active_connection_count: 2,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-device-revoked-banner")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "connect:security.openDeviceSettings" }),
    ).toBeInTheDocument();
    expect(screen.queryByText("connect:connections.empty")).toBeNull();
    expect(screen.queryByText("connect:accounts.title")).toBeNull();
    expect(screen.queryByTestId("emergency-disconnect-card")).toBeNull();
    expect(screen.getByTestId("broker-connections-options-trigger")).toBeInTheDocument();
  });

  it("shows inline emergency disconnect card when deletion failed or subscription expired", async () => {
    context.userInfo = { team: { plan: "essentials", subscription_status: "canceled" } };
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "app",
        connectAction: "blocked",
        canManageConnections: false,
        message: "disconnect_failed",
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: false,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 0,
        broker_plan_active: false,
        active_connection_count: 1,
        deletion_status: "failed",
        recent_auth_valid: true,
        device: null,
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-deletion-failed-banner")).toBeInTheDocument();
    expect(screen.getByTestId("emergency-disconnect-card")).toBeInTheDocument();
  });

  it("shows pending relinks callout when discovered broker accounts match local accounts", async () => {
    setDefaultBrokerMocks();
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerRelinkCandidates.mockResolvedValue([
      {
        providerAccountId: "prov-1",
        institutionAccountId: "inst-1",
        brokerageAuthorization: "auth-1",
        name: "Questrade TFSA",
        accountType: "SECURITIES",
        rawType: "TFSA",
        currency: "CAD",
        institutionName: "Questrade",
        platformId: null,
        accountNumber: "1234",
        isPaper: false,
        candidates: [],
        recommendedAccountId: null,
      },
    ]);

    renderView();

    expect(await screen.findByTestId("pending-relinks-banner")).toBeInTheDocument();
  });

  it("does not query broker relink candidates or inventory when refreshing a gated untrusted device", async () => {
    setDefaultBrokerMocks();
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.getBrokerReadiness.mockResolvedValue({
      uiState: brokerUi({
        managedIn: "app",
        connectAction: "pair_again",
        canManageConnections: false,
        message: "device_revoked",
      }),
      status: {
        connect_in: "app",
        vault_schema_version: 2,
        vault_v2_enabled: true,
        vault_v2_required: true,
        upgrade_eligible: false,
        current_root_epoch: 1,
        e2ee_enabled: true,
        trusted_device_count: 1,
        broker_plan_active: true,
        active_connection_count: 1,
        deletion_status: "none",
        recent_auth_valid: true,
        device: {
          trusted: false,
          signing_key_bound: false,
          signing_key_id: null,
          trusted_key_version: null,
        },
        destructive_reset_confirmation: null,
      },
      hasLocalDeviceTrust: false,
      hasStagedTrustReset: false,
      silentUpgradeCompleted: false,
    });

    renderView();

    expect(await screen.findByTestId("broker-device-revoked-banner")).toBeInTheDocument();
    expect(sync.listBrokerRelinkCandidates).not.toHaveBeenCalled();
    expect(sync.listBrokerConnections).not.toHaveBeenCalled();
    expect(sync.listBrokerAccounts).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "common:refresh" }));
    await waitFor(() => expect(sync.getBrokerReadiness).toHaveBeenCalledTimes(2));
    expect(sync.listBrokerRelinkCandidates).not.toHaveBeenCalled();
    expect(sync.listBrokerConnections).not.toHaveBeenCalled();
    expect(sync.listBrokerAccounts).not.toHaveBeenCalled();
  });

  it("shows Waiting for {broker} in broker settings when sync_status initial_sync_completed is false", async () => {
    setDefaultBrokerMocks();
    context.userInfo = { team: { plan: "essentials", subscription_status: "active" } };
    sync.listBrokerConnections.mockResolvedValue([
      {
        id: "auth-1",
        status: "connected",
        disabled: false,
        brokerage: { display_name: "Questrade" },
      },
    ]);
    sync.listBrokerAccounts.mockResolvedValue([
      {
        id: "ba-1",
        name: "Questrade TFSA",
        brokerage_authorization: "auth-1",
        sync_enabled: true,
        is_paper: false,
        shared_with_household: false,
        sync_status: {
          transactions: { initial_sync_completed: false },
          holdings: { initial_sync_completed: false },
        },
      },
    ]);

    renderView();

    const waitingLabels = await screen.findAllByText("connect:status.waitingForBroker");
    expect(waitingLabels.length).toBeGreaterThan(0);
  });
});
