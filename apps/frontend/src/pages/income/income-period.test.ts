import { describe, expect, it } from "vitest";
import {
  DEFAULT_INCOME_PERIOD,
  incomePeriodForRange,
  incomePeriodView,
  type IncomePeriod,
} from "./income-period";

const TODAY = "2026-06-15";
const dates = (period: IncomePeriod, today = TODAY) => {
  const { startDate, endDate } = incomePeriodView(period, today);
  return [startDate, endDate];
};

describe("income periods", () => {
  it("asks for the dates of each kind of period", () => {
    expect(dates({ kind: "preset", code: "YTD" })).toEqual(["2026-01-01", undefined]);
    expect(dates({ kind: "preset", code: "3Y" })).toEqual(["2023-06-16", undefined]);
    expect(dates({ kind: "preset", code: "5Y" })).toEqual(["2021-06-16", undefined]);
    expect(dates({ kind: "preset", code: "ALL" })).toEqual([undefined, undefined]);
    expect(dates({ kind: "month", monthKey: "2026-02" })).toEqual(["2026-02-01", "2026-02-28"]);
    expect(dates({ kind: "year", year: 2025 })).toEqual(["2025-01-01", "2025-12-31"]);
    expect(dates({ kind: "range", from: "2026-01-05", to: "2026-02-03" })).toEqual([
      "2026-01-05",
      "2026-02-03",
    ]);
  });

  it("counts today's date in one of two consecutive years only", () => {
    expect(dates({ kind: "preset", code: "1Y" })).toEqual(["2025-06-16", undefined]);
    expect(dates({ kind: "preset", code: "1Y" }, "2024-02-29")).toEqual(["2023-03-01", undefined]);
  });

  it("shows the default for a stored period it can't read", () => {
    for (const stored of [
      null,
      { kind: "preset", code: "6M" },
      { kind: "month", monthKey: "2026-13" },
      { kind: "year", year: 2099 },
      { kind: "range", from: "2026-03-01", to: "2026-02-01" },
      { kind: "range", from: "2026-06-16", to: "2026-07-01" },
    ]) {
      expect(incomePeriodView(stored as IncomePeriod, TODAY).period).toEqual(DEFAULT_INCOME_PERIOD);
    }
  });

  it("recognises the presets among picked dates", () => {
    for (const code of ["YTD", "1Y", "3Y", "5Y", "ALL"] as const) {
      const { range } = incomePeriodView({ kind: "preset", code }, TODAY);
      expect(incomePeriodForRange(range, TODAY)).toEqual({ kind: "preset", code });
    }
    expect(
      incomePeriodForRange({ from: new Date(2026, 2, 1), to: new Date(2026, 2, 9) }, TODAY),
    ).toEqual({ kind: "range", from: "2026-03-01", to: "2026-03-09" });
    expect(incomePeriodForRange({ from: new Date(2026, 2, 1), to: undefined }, TODAY)).toBeNull();
  });
});
