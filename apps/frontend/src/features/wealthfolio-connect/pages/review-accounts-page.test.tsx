import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import ReviewAccountsPage from "./review-accounts-page";

const mocks = vi.hoisted(() => ({
  accounts: { accounts: [], isLoading: false, isError: false, refetch: vi.fn() },
  connect: { isConnected: false, userInfo: null as unknown },
  getBrokerReadiness: vi.fn(),
  navigate: vi.fn(),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => mocks.accounts }));
vi.mock("@/pages/layouts/mobile-stack/use-mobile-stack", () => ({
  useBackNavigation: () => vi.fn(),
}));
vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => mocks.connect,
}));
vi.mock("../services/broker-service", () => ({
  getBrokerReadiness: mocks.getBrokerReadiness,
  getInstitutions: vi.fn().mockResolvedValue([]),
  listBrokerConnections: vi.fn().mockResolvedValue([]),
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
  mocks.navigate.mockReset();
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
    readiness: {
      state: "ready",
      vault_schema_version: 2,
      current_root_epoch: 1,
      active_connection_count: 1,
    },
    status: {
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
