import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { expect, it, vi } from "vitest";
import { NewAccountsToast } from "./new-accounts-toast";

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [{ id: "a", platformId: "p-1" }] }),
}));
vi.mock("../services/broker-service", () => ({
  getInstitutions: vi.fn().mockResolvedValue([]),
}));

function renderToast(accounts: { localAccountId: string; institutionName?: string }[]) {
  const onReview = vi.fn();
  const onDismiss = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NewAccountsToast accounts={accounts} onReview={onReview} onDismiss={onDismiss} />
    </QueryClientProvider>,
  );
  return { onReview, onDismiss };
}

it("says how many accounts arrived and from which brokers, once each", async () => {
  const { onReview, onDismiss } = renderToast([
    { localAccountId: "a", institutionName: "Interactive Brokers" },
    { localAccountId: "b", institutionName: "Interactive Brokers" },
    { localAccountId: "c", institutionName: "Chase" },
  ]);

  expect(await screen.findByText("3 new accounts to review")).toBeInTheDocument();
  expect(screen.getByText("From Interactive Brokers and Chase")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Review accounts" }));
  expect(onReview).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(onDismiss).toHaveBeenCalledTimes(1);
});

it("leaves the brokers out when the sync did not name them", async () => {
  renderToast([{ localAccountId: "a" }]);

  expect(await screen.findByText("1 new account to review")).toBeInTheDocument();
  expect(screen.queryByText(/^From/)).toBeNull();
});
