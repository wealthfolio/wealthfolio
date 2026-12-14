import { describe, expect, it } from "vitest";

import { zeroSplit } from "./history-chart";

const points = (...values: number[]) => values.map((totalValue) => ({ totalValue }));

describe("zeroSplit", () => {
  it("puts the split at zero within the line's own range", () => {
    // From 1000 down to -16.43: zero sits 1000 / 1016.43 of the way down, so 158 stays
    // above it whatever padding the chart's scale adds.
    const { zeroOffset, allPositive, allNegative } = zeroSplit(points(1000, 158, 0, -16.43));
    expect(allPositive).toBe(false);
    expect(allNegative).toBe(false);
    expect(zeroOffset).toBeCloseTo(1000 / 1016.43, 6);
    const valueAtSplit = 1000 - zeroOffset * (1000 - -16.43);
    expect(valueAtSplit).toBeCloseTo(0, 6);
  });

  it("uses one colour when the line never crosses zero", () => {
    expect(zeroSplit(points(5, 0, 12))).toMatchObject({ allPositive: true });
    expect(zeroSplit(points(-5, -1))).toMatchObject({ allNegative: true });
  });
});
