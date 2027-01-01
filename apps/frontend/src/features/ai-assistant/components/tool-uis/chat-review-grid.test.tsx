import { act, render } from "@/test/render";
import { beforeEach, describe, expect, it, vi } from "vitest";

interface ReviewProps {
  selectedRows: number[];
  onSelectionChange: (rows: number[]) => void;
  onBulkSetAccount?: (rowIndexes: number[], accountId: string) => void;
}

const mocks = vi.hoisted(() => ({
  isPhone: false,
  review: undefined as ReviewProps | undefined,
}));
vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  useIsMobileViewport: () => mocks.isPhone,
}));
vi.mock("@/pages/activity/import/components/import-review-grid", () => ({
  ImportReviewGrid: (props: ReviewProps) => {
    mocks.review = props;
    return null;
  },
}));
vi.mock("@/pages/activity/import/components/import-review-list", () => ({
  ImportReviewList: (props: ReviewProps) => {
    mocks.review = props;
    return null;
  },
}));
import { ChatReviewGrid } from "./chat-review-grid";

describe("ChatReviewGrid", () => {
  beforeEach(() => {
    mocks.review = undefined;
  });

  it.each([
    ["desktop", false],
    ["phone", true],
  ])("sets the account of the selected rows on a %s", (_, isPhone) => {
    mocks.isPhone = isPhone;
    const onBulkSetAccount = vi.fn();
    render(
      <ChatReviewGrid
        filteredDrafts={[]}
        stats={{
          total: 0,
          valid: 0,
          warning: 0,
          errors: 0,
          duplicates: 0,
          skipped: 0,
          toImport: 0,
        }}
        filter="all"
        onFilterChange={vi.fn()}
        onDraftUpdate={vi.fn()}
        onBulkSkip={vi.fn()}
        onBulkUnskip={vi.fn()}
        onBulkForceImport={vi.fn()}
        onBulkSetAccount={onBulkSetAccount}
      />,
    );
    act(() => mocks.review?.onSelectionChange([1, 2]));
    expect(mocks.review?.selectedRows).toEqual([1, 2]);

    act(() => mocks.review?.onBulkSetAccount?.([1, 2], "acct-1"));

    expect(onBulkSetAccount).toHaveBeenCalledWith([1, 2], "acct-1");
    expect(mocks.review?.selectedRows).toEqual([]);
  });
});
