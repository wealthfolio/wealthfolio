import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";

import type { Account } from "@/lib/types";
import { IncludedAccountsDialog } from "./included-accounts-dialog";

const mocks = vi.hoisted(() => ({
  updateAccount: vi.fn(),
  onClose: vi.fn(),
  accounts: [] as Account[],
}));
vi.mock("@/adapters", () => ({
  getAccountBalances: () => Promise.resolve([]),
  logger: { error: vi.fn() },
  updateAccount: mocks.updateAccount,
}));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: mocks.accounts, isLoading: false }),
}));
vi.mock("@/hooks/use-institutions", () => ({ useBrokerLogos: () => new Map() }));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/components/account-type-icon", () => ({ AccountTypeIconTile: () => null }));

const account = (id: string, group?: string, meta?: string) =>
  ({
    id,
    name: id,
    group,
    meta,
    accountType: "SECURITIES",
    currency: "USD",
    isActive: true,
  }) as Account;

beforeEach(() => {
  vi.clearAllMocks();
  mocks.updateAccount.mockResolvedValue({});
  mocks.accounts = [
    account("Taxable", "Brokerage"),
    account("Joint", "Brokerage"),
    account("Old", undefined, '{"other":1,"includeIn":{"investments":false}}'),
  ];
  render(
    <QueryClientProvider client={new QueryClient()}>
      <IncludedAccountsDialog tab="investments" onClose={mocks.onClose} />
    </QueryClientProvider>,
  );
});

it("saves only the accounts that changed, for this tab alone", async () => {
  fireEvent.click(await screen.findByRole("switch", { name: "Joint" }));
  fireEvent.click(screen.getByRole("switch", { name: "Old" }));
  expect(screen.getByText("2 of 3 included")).toBeInTheDocument();
  expect(mocks.updateAccount).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Save" }));

  await waitFor(() => expect(mocks.onClose).toHaveBeenCalledOnce());
  const saved = new Map<string, Record<string, unknown>>(
    mocks.updateAccount.mock.calls.map(([{ id, meta }]) => [id, JSON.parse(meta ?? "{}")]),
  );
  expect([...saved.keys()].sort()).toEqual(["Joint", "Old"]);
  expect(saved.get("Joint")).toEqual({ includeIn: { investments: false } });
  expect(saved.get("Old")).toMatchObject({ other: 1 });
  expect(saved.get("Old")?.includeIn).not.toEqual({ investments: false });
});

it("turns a group off at once, and Save waits for a change", async () => {
  const save = await screen.findByRole("button", { name: "Save" });
  expect(save).toBeDisabled();
  fireEvent.click(await screen.findByRole("button", { name: "Turn all off" }));
  expect(screen.getByText("0 of 3 included")).toBeInTheDocument();
  expect(save).toBeEnabled();
  fireEvent.click(screen.getByRole("button", { name: "Turn all on" }));
  expect(save).toBeDisabled();
});

it("stays open when saving fails", async () => {
  mocks.updateAccount.mockRejectedValue(new Error("offline"));
  fireEvent.click(await screen.findByRole("switch", { name: "Joint" }));
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).toBeEnabled());
  expect(mocks.onClose).not.toHaveBeenCalled();
});
