import { describe, expect, it } from "vitest";

import { getCashCategoryFromMeta, isIncludedIn, setIncludedInMeta } from "./account-meta";

describe("isIncludedIn", () => {
  it("counts an account without a stored choice", () => {
    for (const meta of [undefined, null, "", "not json", "[]", "{}", '{"includeIn":null}']) {
      expect(isIncludedIn(meta, "investments")).toBe(true);
    }
  });

  it("reads each tab on its own", () => {
    const meta = '{"includeIn":{"investments":false}}';
    expect(isIncludedIn(meta, "investments")).toBe(false);
    expect(isIncludedIn(meta, "netWorth")).toBe(true);
    expect(isIncludedIn(meta, "spending")).toBe(true);
  });
});

describe("setIncludedInMeta", () => {
  it("keeps the other tabs and the rest of the settings", () => {
    const meta = '{"allocation":{"cashCategoryId":"FIXED_INCOME"},"includeIn":{"spending":false}}';
    const updated = setIncludedInMeta(meta, "netWorth", false);

    expect(JSON.parse(updated)).toEqual({
      allocation: { cashCategoryId: "FIXED_INCOME" },
      includeIn: { spending: false, netWorth: false },
    });
    expect(getCashCategoryFromMeta(updated)).toBe("FIXED_INCOME");
    expect(isIncludedIn(setIncludedInMeta(updated, "netWorth", true), "netWorth")).toBe(true);
  });
});
