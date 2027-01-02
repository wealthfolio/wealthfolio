import { ActivityStatus, ActivityType } from "@/lib/constants";
import type { ActivityDetails } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RelinkDuplicateResolutionPanel } from "./relink-duplicate-resolution-panel";

const mocks = vi.hoisted(() => ({
  searchActivities: vi.fn(),
  resolveAmbiguousRelinkActivity: vi.fn(),
  isBalanceHidden: false,
}));

vi.mock("@/adapters", () => ({
  searchActivities: mocks.searchActivities,
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: mocks.isBalanceHidden }),
}));
vi.mock("../services/broker-service", () => ({
  resolveAmbiguousRelinkActivity: mocks.resolveAmbiguousRelinkActivity,
}));

const stagedDraft = {
  id: "draft-1",
  accountId: "acc-1",
  accountName: "TFSA",
  accountCurrency: "CAD",
  activityType: ActivityType.BUY,
  date: "2026-05-02T12:00:00Z",
  quantity: "10",
  unitPrice: "50",
  amount: "505",
  fee: "5",
  currency: "CAD",
  assetSymbol: "VFV",
  status: ActivityStatus.DRAFT,
  needsReview: true,
  metadata: {
    relink_candidate_activity_id: "act-existing",
    relink_match_reason: "shifted_date_or_fee",
  },
} as unknown as ActivityDetails;

const existingCandidate = {
  id: "act-existing",
  accountId: "acc-1",
  accountName: "TFSA",
  accountCurrency: "CAD",
  activityType: ActivityType.BUY,
  date: "2026-05-01T12:00:00Z",
  quantity: "10",
  unitPrice: "50",
  amount: "500",
  fee: "0",
  currency: "CAD",
  assetSymbol: "VFV",
  comment: "User corrected note",
  status: ActivityStatus.POSTED,
  needsReview: false,
} as unknown as ActivityDetails;

function renderPanel(activity: Partial<ActivityDetails> | null, onResolved = vi.fn()) {
  return {
    onResolved,
    ...render(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <FormattingProvider locale="US">
          <RelinkDuplicateResolutionPanel activity={activity} onResolved={onResolved} />
        </FormattingProvider>
      </QueryClientProvider>,
    ),
  };
}

beforeEach(() => {
  mocks.searchActivities.mockReset();
  mocks.resolveAmbiguousRelinkActivity.mockReset();
  mocks.isBalanceHidden = false;
});

afterEach(() => {
  cleanup();
});

describe("RelinkDuplicateResolutionPanel", () => {
  it("compares incoming draft with existing transaction and resolves discard_duplicate", async () => {
    mocks.searchActivities.mockResolvedValue({
      data: [existingCandidate],
      meta: { totalRowCount: 1 },
    });
    mocks.resolveAmbiguousRelinkActivity.mockResolvedValue(existingCandidate);

    const { onResolved } = renderPanel(stagedDraft);

    expect(screen.getByText("Possible duplicate from broker relink")).toBeInTheDocument();
    expect(
      screen.getByText(
        "This broker transaction closely matches an existing transaction with a shifted date or different fee.",
      ),
    ).toBeInTheDocument();
    expect(await screen.findByText("User corrected note")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Discard duplicate" }));
    await waitFor(() =>
      expect(mocks.resolveAmbiguousRelinkActivity).toHaveBeenCalledWith({
        activityId: "draft-1",
        resolution: "discard_duplicate",
      }),
    );
    expect(onResolved).toHaveBeenCalledTimes(1);
  });

  it("resolves keep_both when the user keeps both transactions", async () => {
    mocks.searchActivities.mockResolvedValue({
      data: [existingCandidate],
      meta: { totalRowCount: 1 },
    });
    mocks.resolveAmbiguousRelinkActivity.mockResolvedValue({
      ...stagedDraft,
      status: ActivityStatus.POSTED,
    });

    const { onResolved } = renderPanel(stagedDraft);
    await screen.findByText("User corrected note");

    fireEvent.click(screen.getByRole("button", { name: "Keep both" }));
    await waitFor(() =>
      expect(mocks.resolveAmbiguousRelinkActivity).toHaveBeenCalledWith({
        activityId: "draft-1",
        resolution: "keep_both",
      }),
    );
    expect(onResolved).toHaveBeenCalledTimes(1);
  });

  it("renders nothing for non-relink drafts or posted activities", () => {
    const { container } = renderPanel({
      ...stagedDraft,
      status: ActivityStatus.POSTED,
    });
    expect(container).toBeEmptyDOMElement();
    expect(mocks.searchActivities).not.toHaveBeenCalled();
  });

  it("renders CashActivity/Activity-shaped drafts using activityDate and notes", async () => {
    mocks.searchActivities.mockResolvedValue({ data: [], meta: { totalRowCount: 0 } });

    render(
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <FormattingProvider locale="US">
          <RelinkDuplicateResolutionPanel
            activity={{
              id: "cash-draft-1",
              activityType: ActivityType.WITHDRAWAL,
              activityDate: "2026-06-10T12:00:00Z",
              amount: "42.5",
              currency: "CAD",
              notes: "Coffee shop note",
              status: ActivityStatus.DRAFT,
              needsReview: true,
              metadata: JSON.stringify({
                relink_candidate_activity_id: "cash-existing-1",
                relink_match_reason: "external_reference_changed_details",
              }),
            }}
          />
        </FormattingProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByText("Coffee shop note")).toBeInTheDocument();
    expect(
      screen.getByText(
        "This broker transaction shares a reference with an existing transaction, but key details differ.",
      ),
    ).toBeInTheDocument();
    expect(
      await screen.findByText("Original transaction details are unavailable."),
    ).toBeInTheDocument();
  });
});
