import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Account } from "@/lib/types";
import { ImporterMappingPanel } from "./importer-mapping-panel";

const { accounts, isPhone } = vi.hoisted(() => ({
  accounts: [
    { id: "tfsa", name: "TFSA", accountType: "SECURITIES", currency: "CAD" },
    { id: "rrsp", name: "RRSP", accountType: "SECURITIES", currency: "CAD" },
  ] as Account[],
  isPhone: { value: false },
}));

vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => isPhone.value }));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));

vi.mock("@/components/account-selector", () => ({
  AccountSelector: ({
    selectedAccount,
    setSelectedAccount,
  }: {
    selectedAccount?: Account;
    setSelectedAccount: (account: Account) => void;
  }) => (
    <button onClick={() => setSelectedAccount(accounts[1])}>
      {selectedAccount?.name ?? "Choose account"}
    </button>
  ),
}));
vi.mock("./template-picker", () => ({ TemplatePicker: () => null }));

function renderPanel(recognized = true, readsAccounts = true) {
  const onAccountChange = vi.fn();
  render(
    <ImporterMappingPanel
      templates={[]}
      selectedTemplateId="system_wealthsimple"
      onSelectTemplate={vi.fn()}
      importerName="Wealthsimple"
      recognized={recognized}
      readsAccounts={readsAccounts}
      statementAccounts={[
        { reference: "WK0000001CAD", count: 3, mappedAccountId: "tfsa" },
        { reference: "WK0000002CAD", count: 1 },
      ]}
      accounts={accounts}
      onAccountChange={onAccountChange}
      unassignedRowsCount={0}
    />,
  );
  return onAccountChange;
}

describe("ImporterMappingPanel", () => {
  beforeEach(() => {
    isPhone.value = false;
  });

  it("assigns an account to each account in the file", () => {
    const onAccountChange = renderPanel();

    expect(screen.getByText("Read by the Wealthsimple importer")).toBeInTheDocument();
    expect(screen.getByText("WK0000001CAD")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "TFSA" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Choose account" }));
    expect(onAccountChange).toHaveBeenCalledWith("WK0000002CAD", "rrsp");
  });

  it("says rows go to the chosen account when the file names none", () => {
    renderPanel(true, false);

    expect(screen.getByText(/in the account you chose/)).toBeInTheDocument();
  });

  it("says so when the importer doesn't recognize the file", () => {
    renderPanel(false);

    expect(screen.getByText("The Wealthsimple importer can't read this file")).toBeInTheDocument();
    expect(screen.queryByText("WK0000001CAD")).toBeNull();
  });

  it("assigns an account from the phone account sheet", () => {
    isPhone.value = true;
    const onAccountChange = renderPanel();

    expect(screen.queryByRole("button", { name: "Choose account" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Select an account" }));
    const sheet = screen.getByRole("dialog");
    expect(within(sheet).getByText("WK0000002CAD")).toBeInTheDocument();
    fireEvent.click(within(sheet).getByRole("button", { name: /RRSP/ }));

    expect(onAccountChange).toHaveBeenCalledWith("WK0000002CAD", "rrsp");
  });
});
