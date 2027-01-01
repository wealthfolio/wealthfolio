import { expect, it } from "vitest";
import { partialOwnershipPct } from "./ownership";

it("returns a share only when it is below 100%", () => {
  expect(partialOwnershipPct({ ownership_pct: "50" })).toBe(50);
  expect(partialOwnershipPct({ ownership_pct: 33.33 })).toBe(33.33);
  for (const ownership_pct of ["100", "", "half", "50garbage", null, undefined]) {
    expect(partialOwnershipPct({ ownership_pct })).toBeNull();
  }
  expect(partialOwnershipPct()).toBeNull();
});
