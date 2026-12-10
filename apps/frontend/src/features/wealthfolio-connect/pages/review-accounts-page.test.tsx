import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, expect, it, vi } from "vitest";
import ReviewAccountsPage from "./review-accounts-page";

const mocks = vi.hoisted(() => ({
  accounts: { accounts: [], isLoading: false, isError: false, refetch: vi.fn() },
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => mocks.accounts }));
vi.mock("@/pages/layouts/mobile-stack/use-mobile-stack", () => ({
  useBackNavigation: () => vi.fn(),
}));
vi.mock("../providers/wealthfolio-connect-provider", () => ({
  useWealthfolioConnect: () => ({ isConnected: false, userInfo: null }),
}));
vi.mock("../services/broker-service", () => ({
  getInstitutions: vi.fn().mockResolvedValue([]),
  listBrokerConnections: vi.fn().mockResolvedValue([]),
}));

function renderPage() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <ReviewAccountsPage />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mocks.accounts = { accounts: [], isLoading: false, isError: false, refetch: vi.fn() };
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
