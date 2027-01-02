import { beforeEach, describe, expect, it, vi } from "vitest";
import { fetchUnresolvedRelinkDuplicateCounts } from "./use-broker-relink";

const mocks = vi.hoisted(() => ({
  searchActivities: vi.fn(),
}));

vi.mock("@/adapters", () => ({
  searchActivities: mocks.searchActivities,
}));

describe("fetchUnresolvedRelinkDuplicateCounts", () => {
  beforeEach(() => {
    mocks.searchActivities.mockReset();
  });

  it("counts unresolved relink duplicates per account across pages and ignores ordinary drafts", async () => {
    mocks.searchActivities
      .mockResolvedValueOnce({
        data: [
          {
            id: "d1",
            accountId: "acc-1",
            status: "DRAFT",
            needsReview: true,
            metadata: { relink_candidate_activity_id: "orig-1" },
          },
          {
            id: "d2",
            accountId: "acc-1",
            status: "DRAFT",
            needsReview: true,
            metadata: { relink_candidate_activity_id: "orig-2" },
          },
          {
            id: "ordinary-draft",
            accountId: "acc-1",
            status: "DRAFT",
            needsReview: true,
            metadata: {},
          },
          {
            id: "resolved-posted",
            accountId: "acc-2",
            status: "POSTED",
            needsReview: false,
            metadata: { relink_candidate_activity_id: "orig-3" },
          },
        ],
        meta: { totalRowCount: 5 },
      })
      .mockResolvedValueOnce({
        data: [
          {
            id: "d3",
            accountId: "acc-2",
            status: "DRAFT",
            needsReview: true,
            metadata: { relink_candidate_activity_id: "orig-4" },
          },
        ],
        meta: { totalRowCount: 5 },
      });

    const counts = await fetchUnresolvedRelinkDuplicateCounts();

    expect(mocks.searchActivities).toHaveBeenCalledTimes(2);
    expect(counts).toEqual({ "acc-1": 2, "acc-2": 1 });
  });
});
