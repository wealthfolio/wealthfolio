import { describe, expect, it } from "vitest";
import { chartRows } from "./performance-chart";

function days(from: string, count: number, step = 0.01) {
  const start = Date.parse(`${from}T00:00:00Z`);
  return Array.from({ length: count }, (_, day) => ({
    date: new Date(start + day * 86_400_000).toISOString().slice(0, 10),
    value: day * step,
  }));
}

describe("chartRows", () => {
  it("spans every line's dates, so a line older than the active one keeps its history", () => {
    const { plotted, rows } = chartRows(
      [
        { id: "young", name: "Young", returns: days("2026-01-03", 2) },
        { id: "old", name: "Old", returns: days("2026-01-01", 4) },
      ],
      false,
    );

    expect(plotted).toEqual(["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-04"]);
    expect(rows[0]).toEqual({ date: "2026-01-01", old: 0 });
    expect(rows[2]).toEqual({ date: "2026-01-03", young: 0, old: 0.02 });
  });

  it("carries a benchmark's last value over days it has no quote, only while it runs", () => {
    const { rows } = chartRows(
      [
        { id: "account", name: "Account", returns: days("2026-01-01", 5) },
        {
          id: "SPY",
          name: "SPY",
          type: "symbol",
          returns: [
            { date: "2026-01-02", value: 0.1 },
            { date: "2026-01-04", value: 0.2 },
          ],
        },
      ],
      false,
    );

    expect(rows.map((row) => row.SPY)).toEqual([undefined, 0.1, 0.1, 0.2, undefined]);
  });

  it("leaves an account's missing day empty rather than repeat its last return", () => {
    const { rows } = chartRows(
      [
        { id: "benchmark", name: "SPY", type: "symbol", returns: days("2026-01-01", 3) },
        {
          id: "account",
          name: "Account",
          returns: [
            { date: "2026-01-01", value: 0 },
            { date: "2026-01-03", value: 0.2 },
          ],
        },
      ],
      false,
    );

    expect(rows.map((row) => row.account)).toEqual([0, undefined, 0.2]);
  });

  it("keeps each line's first and last date when a phone thins the points", () => {
    const { plotted } = chartRows(
      [
        { id: "old", name: "Old", returns: days("2025-01-01", 500) },
        { id: "young", name: "Young", returns: days("2025-06-03", 100) },
      ],
      true,
    );

    expect(plotted.length).toBeLessThanOrEqual(164);
    expect(plotted).toContain("2025-06-03");
    expect(plotted).toContain("2025-09-10");
    expect(plotted.at(-1)).toBe("2026-05-15");
  });
});
