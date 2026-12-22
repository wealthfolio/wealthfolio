import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { CashActivityReclassification } from "./cash-activity-reclassification";

vi.mock("@/adapters", () => ({ updateActivity: vi.fn() }));
vi.mock("@/features/spending/components/activity-split-review-provider", () => ({
  isActivityEditCancelled: () => false,
  useActivitySplitReview: () => vi.fn(),
}));

const linkedWithdrawal = {
  id: "out-1",
  accountId: "acc-1",
  activityType: "TRANSFER_OUT",
  sourceGroupId: "group-1",
  counterpartActivityId: "in-1",
  currency: "USD",
  date: "2026-04-01T12:00:00Z",
};

function renderAction(canChangeType: boolean) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <CashActivityReclassification activity={linkedWithdrawal} canChangeType={canChangeType} />
    </QueryClientProvider>,
  );
}

describe("CashActivityReclassification on a linked transfer leg", () => {
  it("tells the user to unlink first where the sheet can't change the type", () => {
    renderAction(false);
    expect(screen.getByText(/Use Unlink transfer first/)).toBeInTheDocument();
  });

  it("renders nothing where Change type unlinks the leg as it saves", () => {
    const { container } = renderAction(true);
    expect(screen.queryByText(/Use Unlink transfer first/)).not.toBeInTheDocument();
    // No empty wrapper either: it would leave a gap above the type picker.
    expect(container).toBeEmptyDOMElement();
  });
});
