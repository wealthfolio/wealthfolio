import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Account } from "@/lib/types";
import SettingsAccountsPage from "./accounts-page";

const { mutate, account } = vi.hoisted(() => ({
  mutate: vi.fn(),
  account: {
    id: "checking",
    name: "Checking",
    accountType: "CASH",
    currency: "USD",
    isActive: true,
    isArchived: false,
    meta: '{"includeIn":{"spending":true}}',
  },
}));

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [account], isLoading: false }),
}));
vi.mock("@/features/wealthfolio-connect", () => ({ getInstitutions: () => Promise.resolve([]) }));
vi.mock("@/features/wealthfolio-connect/hooks/use-show-connect-account-link", () => ({
  useShowConnectAccountLink: () => false,
}));
vi.mock("./components/use-account-mutations", () => ({
  useAccountMutations: () => ({
    updateAccountMutation: { mutate },
    deleteAccountMutation: { mutate: vi.fn() },
  }),
}));
vi.mock("./components/account-edit-modal", () => ({ AccountEditModal: () => null }));
vi.mock("./components/account-item", () => ({
  AccountItem: (props: {
    account: Account;
    onHide: (account: Account, hide: boolean) => void;
    onArchive: (account: Account, archive: boolean) => void;
  }) => (
    <>
      <button onClick={() => props.onHide(props.account, true)}>hide</button>
      <button onClick={() => props.onArchive(props.account, true)}>archive</button>
    </>
  ),
}));

describe("SettingsAccountsPage", () => {
  beforeEach(() => mutate.mockClear());

  it.each([
    ["hide", { isActive: false, isArchived: false }],
    ["archive", { isActive: true, isArchived: true }],
  ])("%s leaves the stored settings alone", (action, expected) => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>
          <SettingsAccountsPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getByText(action));

    const sent = mutate.mock.calls[0][0] as Account;
    expect(sent).toMatchObject({ id: "checking", ...expected });
    expect(sent.meta).toBeUndefined();
  });
});
