import { describe, expect, it } from "vitest";

import { liabilityAccountId, liabilityDetailPath } from "./utils";

describe("liability keys", () => {
  it("finds the account behind a card or a margin loan", () => {
    expect(liabilityAccountId("CREDIT_CARD:amex")).toBe("amex");
    expect(liabilityAccountId("BORROWING:margin")).toBe("margin");
    expect(liabilityAccountId("loan-1")).toBeNull();
  });

  it("opens the account page for cards and margin, the holding page for loans", () => {
    expect(liabilityDetailPath("BORROWING:margin")).toBe("/accounts/margin");
    expect(liabilityDetailPath("CREDIT_CARD:amex")).toBe("/accounts/amex");
    expect(liabilityDetailPath("loan-1")).toBe("/holdings/loan-1");
  });
});
