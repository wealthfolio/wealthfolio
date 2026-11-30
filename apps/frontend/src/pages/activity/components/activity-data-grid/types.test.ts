import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import { getProviderMappingReasons, toLocalTransaction } from "./types";

function activityWithBoundary(isExternal?: boolean): ActivityDetails {
  return {
    id: "activity-1",
    accountId: "account-1",
    accountName: "Cash",
    accountCurrency: "USD",
    activityType: "CREDIT",
    subtype: "REIMBURSEMENT",
    date: new Date("2026-08-12T12:00:00Z"),
    quantity: null,
    unitPrice: null,
    amount: "100",
    fee: null,
    currency: "USD",
    needsReview: false,
    createdAt: new Date("2026-08-12T12:00:00Z"),
    updatedAt: new Date("2026-08-12T12:00:00Z"),
    assetId: "",
    assetSymbol: "",
    metadata: typeof isExternal === "boolean" ? { flow: { is_external: isExternal } } : undefined,
  };
}

describe("toLocalTransaction", () => {
  it.each([true, false])("preserves an explicit %s boundary", (isExternal) => {
    expect(toLocalTransaction(activityWithBoundary(isExternal)).isExternal).toBe(isExternal);
  });

  it("leaves out a note that repeats the description, except on a grouped row", () => {
    const text = "CARD TESCO 3021";
    const row = { ...activityWithBoundary(), description: text, comment: text };
    expect(toLocalTransaction(row)).toMatchObject({ description: text, comment: undefined });
    expect(toLocalTransaction({ ...row, comment: "Weekly shop" }).comment).toBe("Weekly shop");
    expect(toLocalTransaction({ ...row, sourceGroupId: "pair" }).comment).toBe(text);
  });

  it("keeps a missing boundary distinct from explicit false", () => {
    expect(toLocalTransaction(activityWithBoundary()).isExternal).toBeUndefined();
  });
});

describe("getProviderMappingReasons", () => {
  it("returns provider-supplied mapping reasons", () => {
    expect(
      getProviderMappingReasons({
        metadata: {
          mapping_reasons: ["Ambiguous activity type", "Manual review requested"],
        },
      }),
    ).toEqual(["Ambiguous activity type", "Manual review requested"]);
  });

  it("ignores malformed, blank, and duplicate reasons", () => {
    expect(
      getProviderMappingReasons({
        metadata: {
          mapping_reasons: [" Unknown mapping ", "Unknown mapping", "", null, 42],
        },
      }),
    ).toEqual(["Unknown mapping"]);
  });

  it("returns no reasons when the provider supplied none", () => {
    expect(getProviderMappingReasons({})).toEqual([]);
    expect(getProviderMappingReasons({ metadata: { mapping_reasons: "Unknown" } })).toEqual([]);
  });
});
