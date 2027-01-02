import { brokerUi } from "@/features/wealthfolio-connect/lib/broker-ui-state.fixture";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ReviewAccountsPage from "./review-accounts-page";

const mocks = vi.hoisted(() => ({
  accounts: { accounts: [] as unknown[], isLoading: false, isError: false, refetch: vi.fn() },
  connect: { isConnected: false, userInfo: null as unknown },
  getBrokerReadiness: vi.fn(),
  listBrokerRelinkCandidates: vi.fn(),
  listBrokerAccounts: vi.fn(),
  navigate: vi.fn(),
  goBack: vi.fn(),
  updateAccount: vi.fn(),
}));
vi.mock("@/adapters", () => ({
  updateAccount: mocks.updateAccount,
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: false, accountIds: [] }),
  useSpendingSettingsMutation: () => ({ mutateAsync: vi.fn() }),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => mocks.accounts }));
vi.mock("@/pages/layouts/mobile-stack/use-mobile-stack", () => ({
  useBackNavigation: () => mocks.goBack,
}));
vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => mocks.connect,
}));
vi.mock("../services/broker-service", () => ({
  getBrokerReadiness: mocks.getBrokerReadiness,
  getInstitutions: vi.fn().mockResolvedValue([]),
  listBrokerConnections: vi.fn().mockResolvedValue([]),
  listBrokerAccounts: mocks.listBrokerAccounts,
  listBrokerRelinkCandidates: mocks.listBrokerRelinkCandidates,
  previewBrokerRelink: vi.fn(),
  resolveBrokerRelink: vi.fn(),
}));
vi.mock("react-router-dom", async () => {
  const actual = await vi.importActual<typeof import("react-router-dom")>("react-router-dom");
  return {
    ...actual,
    useNavigate: () => mocks.navigate,
  };
});

function renderPage() {
  return render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <ReviewAccountsPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mocks.accounts = { accounts: [], isLoading: false, isError: false, refetch: vi.fn() };
  mocks.connect = { isConnected: false, userInfo: null };
  mocks.getBrokerReadiness.mockResolvedValue(null);
  mocks.listBrokerRelinkCandidates.mockResolvedValue([]);
  mocks.listBrokerAccounts.mockResolvedValue([]);
  mocks.navigate.mockReset();
  mocks.goBack.mockReset();
  mocks.updateAccount.mockReset().mockResolvedValue({});
});

afterEach(() => {
  cleanup();
});

it("says there is nothing to review only after accounts load", () => {
  renderPage();

  expect(screen.getByText("No accounts to review.")).toBeInTheDocument();
  expect(screen.queryByText("Failed to load accounts")).not.toBeInTheDocument();
});

it("offers a retry when accounts fail to load", () => {
  mocks.accounts.isError = true;
  renderPage();

  expect(screen.getByText("Failed to load accounts")).toBeInTheDocument();
  expect(screen.queryByText("No accounts to review.")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(mocks.accounts.refetch).toHaveBeenCalledTimes(1);
});

it("navigates to in-app settings instead of legacy web portal for Vault v2 users", async () => {
  mocks.connect = {
    isConnected: true,
    userInfo: { id: "user-1", team: { plan: "essentials", subscription_status: "active" } },
  };
  mocks.getBrokerReadiness.mockResolvedValue({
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

  renderPage();

  const manageButton = await screen.findByRole("button", { name: "Manage connections" });
  fireEvent.click(manageButton);
  await waitFor(() => expect(mocks.navigate).toHaveBeenCalledWith("/settings/connect"));
});

it("renders pending relink candidates when discovered accounts match existing local accounts", async () => {
  mocks.connect = {
    isConnected: true,
    userInfo: { id: "user-1", team: { plan: "essentials", subscription_status: "active" } },
  };
  mocks.getBrokerReadiness.mockResolvedValue({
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
  mocks.listBrokerRelinkCandidates.mockResolvedValue([
    {
      providerAccountId: "prov-relink-99",
      institutionAccountId: "inst-99",
      brokerageAuthorization: "auth-1",
      name: "Questrade TFSA",
      accountType: "SECURITIES",
      rawType: "TFSA",
      currency: "CAD",
      institutionName: "Questrade",
      platformId: null,
      accountNumber: "99887766",
      isPaper: false,
      recommendedAccountId: "acc-old",
      candidates: [
        {
          localAccountId: "acc-old",
          localAccountName: "My TFSA",
          accountType: "SECURITIES",
          currency: "CAD",
          trackingMode: "TRANSACTIONS",
          platformId: null,
          accountNumber: "99887766",
          isArchived: false,
          isCurrentlyConnected: false,
          previousProviderAccountId: "prov-old",
          confidence: "high",
          reason: "institution_account_id",
        },
      ],
    },
  ]);

  renderPage();

  expect(await screen.findByText("Match your account")).toBeInTheDocument();
  expect(screen.getByText("Questrade TFSA")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Connect account" })).toBeInTheDocument();
});

it("stays on the page after saving new accounts when pending relinks remain, while Not now still navigates back", async () => {
  mocks.connect = {
    isConnected: true,
    userInfo: { id: "user-1", team: { plan: "essentials", subscription_status: "active" } },
  };
  mocks.accounts = {
    accounts: [
      {
        id: "new-acc-1",
        name: "New Margin",
        accountType: "SECURITIES",
        currency: "USD",
        isDefault: false,
        isActive: true,
        isArchived: false,
        trackingMode: "NOT_SET",
        providerAccountId: "prov-new-1",
        meta: JSON.stringify({ pending_review: true }),
      },
    ],
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  };
  mocks.getBrokerReadiness.mockResolvedValue({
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
  mocks.listBrokerRelinkCandidates.mockResolvedValue([
    {
      providerAccountId: "prov-relink-99",
      institutionAccountId: "inst-99",
      brokerageAuthorization: "auth-1",
      name: "Questrade TFSA",
      accountType: "SECURITIES",
      rawType: "TFSA",
      currency: "CAD",
      institutionName: "Questrade",
      platformId: null,
      accountNumber: "99887766",
      isPaper: false,
      recommendedAccountId: null,
      candidates: [],
    },
  ]);

  renderPage();

  await screen.findByText("Questrade TFSA");
  fireEvent.click(screen.getByRole("button", { name: "Save and sync" }));
  await waitFor(() => expect(mocks.updateAccount).toHaveBeenCalledTimes(1));
  expect(mocks.goBack).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Not now" }));
  expect(mocks.goBack).toHaveBeenCalledTimes(1);
});
