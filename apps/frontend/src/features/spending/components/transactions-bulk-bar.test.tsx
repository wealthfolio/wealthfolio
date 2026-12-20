import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import { render, screen } from "@/test/render";
import { TransactionsBulkBar } from "./transactions-bulk-bar";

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
