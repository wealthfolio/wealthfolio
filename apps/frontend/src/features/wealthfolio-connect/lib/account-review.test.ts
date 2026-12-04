import { describe, expect, it } from "vitest";
import type { Account } from "@/lib/types";
import {
  accountsToReview,
  clearPendingReview,
  connectionId,
  institutionName,
  isPendingReview,
  newAccountsNotice,
} from "./account-review";

const account = (fields: Partial<Account>) => ({ id: "a", name: "A", ...fields }) as Account;

describe("isPendingReview", () => {
  it("is true only for the mark broker sync writes", () => {
    expect(isPendingReview({ meta: JSON.stringify({ pending_review: true }) })).toBe(true);
    expect(isPendingReview({ meta: JSON.stringify({ pending_review: false }) })).toBe(false);
    expect(isPendingReview({ meta: JSON.stringify({ raw_type: "TFSA" }) })).toBe(false);
    expect(isPendingReview({ meta: "not json" })).toBe(false);
    expect(isPendingReview({ meta: undefined })).toBe(false);
  });
});

describe("clearPendingReview", () => {
  it("removes the mark and keeps every other key", () => {
    const meta = JSON.stringify({
      pending_review: true,
      raw_type: "TFSA",
      accounting: { costBasisMethod: "FIFO" },
    });

    expect(JSON.parse(clearPendingReview(meta) ?? "")).toEqual({
      raw_type: "TFSA",
      accounting: { costBasisMethod: "FIFO" },
    });
  });

  it("leaves metadata without the mark as it is", () => {
    const meta = JSON.stringify({ raw_type: "TFSA" });
    expect(clearPendingReview(meta)).toBe(meta);
    expect(clearPendingReview("not json")).toBe("not json");
    expect(clearPendingReview(undefined)).toBeUndefined();
  });
});

describe("accountsToReview", () => {
  it("keeps synced accounts with no tracking mode or with the mark", () => {
    const unset = account({ id: "unset", providerAccountId: "p1", trackingMode: "NOT_SET" });
    const pending = account({
      id: "pending",
      providerAccountId: "p2",
      trackingMode: "HOLDINGS",
      meta: JSON.stringify({ pending_review: true }),
    });
    const reviewed = account({ id: "done", providerAccountId: "p3", trackingMode: "HOLDINGS" });
    const manual = account({ id: "manual", trackingMode: "NOT_SET" });

    expect(accountsToReview([unset, pending, reviewed, manual])).toEqual([unset, pending]);
  });
});

describe("institutionName and connectionId", () => {
  it("read what broker sync recorded, and nothing from other metadata", () => {
    const meta = JSON.stringify({ institution_name: "Fidelity", brokerage_authorization: "c-1" });
    expect(institutionName({ meta })).toBe("Fidelity");
    expect(connectionId({ meta })).toBe("c-1");
    expect(institutionName({ meta: JSON.stringify({ institution_name: " " }) })).toBeUndefined();
    expect(connectionId({ meta: JSON.stringify({ accounting: {} }) })).toBeUndefined();
    expect(connectionId({ meta: undefined })).toBeUndefined();
  });
});

describe("newAccountsNotice", () => {
  it("opens the review from a Connect page and toasts elsewhere", () => {
    expect(newAccountsNotice("/connect")).toBe("open");
    expect(newAccountsNotice("/settings/connect/")).toBe("open");
    expect(newAccountsNotice("/connect/review")).toBe("none");
    expect(newAccountsNotice("/dashboard")).toBe("toast");
    expect(newAccountsNotice("/settings/accounts")).toBe("toast");
  });
});
