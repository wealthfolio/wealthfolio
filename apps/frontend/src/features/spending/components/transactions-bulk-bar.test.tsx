import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import { render, screen } from "@/test/render";
import { TransactionsBulkBar, TransactionsPhoneBulkBar } from "./transactions-bulk-bar";

// The pickers load their own data; only their triggers matter here.
vi.mock("./payee-picker", () => ({
  PayeePopover: ({ trigger }: { trigger: ReactNode }) => trigger,
}));
vi.mock("./quick-categorize-popover", () => ({
  QuickCategorizePopover: ({ trigger }: { trigger: ReactNode }) => trigger,
}));
vi.mock("./quick-event-popover", () => ({
  QuickEventPopover: ({ trigger }: { trigger: ReactNode }) => trigger,
}));

function renderBar(reviewCount: number, onApprove = vi.fn()) {
  render(
    <TransactionsBulkBar
      selectedCount={3}
      categoryScope={null}
      onCategorize={vi.fn()}
      onTagEvent={vi.fn()}
      onSetPayee={vi.fn()}
      onDelete={vi.fn()}
      onClearSelection={vi.fn()}
      reviewCount={reviewCount}
      onApprove={onApprove}
    />,
  );
  return onApprove;
}

describe("TransactionsBulkBar", () => {
  it("approves the selected transactions that need review", async () => {
    const user = userEvent.setup();
    const onApprove = renderBar(2);

    await user.click(screen.getByRole("button", { name: "Approve 2" }));

    expect(onApprove).toHaveBeenCalledOnce();
  });

  it("hides Approve when no selected transaction needs review", () => {
    renderBar(0);

    expect(screen.queryByRole("button", { name: /approve/i })).not.toBeInTheDocument();
  });
});

describe("TransactionsPhoneBulkBar", () => {
  function renderPhoneBar(selectedCount: number) {
    const handlers = { onDelete: vi.fn(), onDone: vi.fn(), onToggleSelectAll: vi.fn() };
    render(
      <TransactionsPhoneBulkBar
        selectedCount={selectedCount}
        net={{
          converted: null,
          byCurrency: selectedCount ? [{ currency: "USD", amount: -20 }] : [],
        }}
        categoryScope={null}
        onCategorize={vi.fn()}
        onTagEvent={vi.fn()}
        onSetPayee={vi.fn()}
        allSelected={false}
        {...handlers}
      />,
    );
    return handlers;
  }

  it("waits for a selection, and can be left without one", async () => {
    const user = userEvent.setup();
    const { onDone, onToggleSelectAll } = renderPhoneBar(0);

    await user.click(screen.getByText("Select All"));
    expect(onToggleSelectAll).toHaveBeenCalledOnce();
    for (const name of ["Categorize", "Set payee", "Tag event", "Delete"]) {
      expect(screen.getByRole("button", { name })).toBeDisabled();
    }
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(onDone).toHaveBeenCalledOnce();
  });

  it("says why a mixed selection cannot be categorized", () => {
    renderPhoneBar(2);
    expect(screen.getByRole("button", { name: "Categorize" })).toBeDisabled();
    expect(screen.getByText(/^To categorize, select only/)).toBeInTheDocument();
  });

  it("acts on the selection and shows what it adds up to", async () => {
    const user = userEvent.setup();
    const { onDelete } = renderPhoneBar(2);

    expect(screen.getByText("2 selected")).toBeInTheDocument();
    expect(screen.getByText("Selected net")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(onDelete).toHaveBeenCalledOnce();
  });
});
