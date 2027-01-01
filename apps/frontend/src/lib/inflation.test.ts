import { describe, expect, it } from "vitest";
import { deflator } from "./inflation";

describe("monthly price index", () => {
  const index = deflator({ "2025-03": 105, "2025-01": 100, "2025-04": 104 })!;

  it("divides compounded growth by price growth over the same period", () => {
    expect(index.realReturn(0.1, "2025-01-31", "2025-03-01")).toBeCloseTo(1.1 / 1.05 - 1);
    expect(index.realReturn(0, "2025-03-01", "2025-04-01")).toBeCloseTo(105 / 104 - 1);
    expect(index.realReturn(-1, "2025-01-01", "2025-04-30")).toBe(-1);
  });

  it("uses latest dollars, carrying observations forward but never backward", () => {
    expect(index.latest).toBe("2025-04");
    expect(index.balanceFactor("2025-02-14")).toBe(1.04);
    expect(index.balanceFactor("2025-05-01")).toBe(1);
    expect(index.realReturn(0.1, "2025-02-01", "2025-06-01")).toBeCloseTo(1.1 / 1.04 - 1);
    expect(index.balanceFactor("2024-12-31")).toBeNull();
    expect(index.realReturn(0.1, "2024-12-31", "2025-03-01")).toBeNull();
    expect(deflator({})).toBeNull();
  });
});
