import { render, screen } from "@/test/render";
import { expect, it, vi } from "vitest";
import { DeleteTransactionsDialog } from "./delete-transactions-dialog";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

it("says a deletion cannot be undone", () => {
  render(<DeleteTransactionsDialog open count={2} onConfirm={vi.fn()} onCancel={vi.fn()} />);

  expect(screen.getByText(/cannot be undone/i)).toBeInTheDocument();
});

it("says which rows can be restored instead of that none can", () => {
  render(
    <DeleteTransactionsDialog
      open
      count={2}
      note="Both sides go."
      restoreNote="Some can be restored."
      onConfirm={vi.fn()}
      onCancel={vi.fn()}
    />,
  );

  expect(screen.getByText(/Both sides go\. Some can be restored\.$/)).toBeInTheDocument();
  expect(screen.queryByText(/cannot be undone/i)).not.toBeInTheDocument();
});
