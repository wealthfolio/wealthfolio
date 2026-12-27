import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import { useActivitySelection } from "./use-activity-selection";

const mutateAsync = vi.hoisted(() => vi.fn());
vi.mock("./use-activity-mutations", () => ({
  useActivityMutations: () => ({ saveActivitiesMutation: { mutateAsync, isPending: false } }),
}));

const activity = (id: string, fields: Partial<ActivityDetails> = {}) =>
  ({
    id,
    accountId: "acc",
    activityType: "BUY",
    date: "2026-12-01T00:00:00+00:00",
    currency: "USD",
    amount: "100",
    assetId: "asset-1",
    status: "POSTED",
    needsReview: false,
    ...fields,
  }) as ActivityDetails;

const ids = (activities: ActivityDetails[]) => activities.map(({ id }) => id);

beforeEach(() => {
  mutateAsync.mockReset().mockResolvedValue({ errors: [], deleted: [{}, {}] });
});

describe("useActivitySelection", () => {
  it("starts with the row it began from, and drops rows a filter hides", () => {
    const { result, rerender } = renderHook(({ list }) => useActivitySelection(list), {
      initialProps: { list: [activity("a"), activity("b")] },
    });
    act(() => result.current.start("a"));
    act(() => result.current.toggle("b"));
    expect(result.current.allSelected).toBe(true);

    rerender({ list: [activity("b"), activity("c")] });
    expect(ids(result.current.selected)).toEqual(["b"]);
  });

  it("approves only selected rows in review that have their amount", async () => {
    const list = [
      activity("reviewed"),
      activity("draft", { needsReview: true, status: "DRAFT" }),
      activity("no-amount", { needsReview: true, amount: null }),
    ];
    const { result } = renderHook(() => useActivitySelection(list));
    act(() => result.current.start());
    act(() => result.current.toggleAll());
    await act(() => result.current.approve());

    expect(mutateAsync).toHaveBeenCalledExactlyOnceWith({
      updates: [
        {
          id: "draft",
          accountId: "acc",
          activityType: "BUY",
          activityDate: "2026-12-01T00:00:00+00:00",
          currency: "USD",
          asset: { id: "asset-1" },
          needsReview: false,
          status: "POSTED",
        },
      ],
    });
  });

  it("deletes the selection, and keeps it when the server refuses", async () => {
    const list = [activity("a"), activity("b")];
    const { result } = renderHook(() => useActivitySelection(list));
    act(() => result.current.start("a"));

    mutateAsync.mockResolvedValueOnce({ errors: [{ message: "no" }], deleted: [] });
    await act(() => result.current.remove());
    expect(ids(result.current.selected)).toEqual(["a"]);

    await act(() => result.current.remove());
    expect(mutateAsync).toHaveBeenLastCalledWith({ deleteIds: ["a"] });
    expect(result.current.selected).toEqual([]);
    expect(result.current.active).toBe(true);
  });
});
