import type { ReturnData } from "@/lib/types";
import { describe, expect, it } from "vitest";
import {
  monthlyReturns,
  monthlyReturnScale,
  yearBarScale,
  type YearReturns,
} from "./monthly-returns";

/** A close on every calendar day, its cumulative return given by `value`. */
function dailySeries(from: string, to: string, value: (date: string, index: number) => number) {
  const series: ReturnData[] = [];
  const end = Date.parse(to);
  for (let time = Date.parse(from), index = 0; time <= end; time += 86_400_000, index += 1) {
    const date = new Date(time).toISOString().slice(0, 10);
    series.push({ date, value: value(date, index) });
  }
  return series;
}

const TODAY = "2026-11-30";

function year(years: YearReturns[], value: number) {
  const found = years.find((item) => item.year === value);
  if (!found) throw new Error(`no ${value}`);
  return found;
}

describe("monthlyReturns", () => {
  it("measures each month from the last close of the month before", () => {
    const years = monthlyReturns(
      [
        { date: "2024-12-31", value: 0 },
        { date: "2025-01-15", value: 0.5 },
        { date: "2025-01-31", value: 0.1 },
        { date: "2025-02-28", value: 0.21 },
      ],
      { today: TODAY },
    );

    const { months, total } = year(years, 2025);
    expect(months[0]?.value).toBeCloseTo(0.1, 12);
    expect(months[1]?.value).toBeCloseTo(0.1, 12);
    expect(months.slice(2)).toEqual(Array(10).fill(null));
    expect(total?.value).toBeCloseTo(0.21, 12);
  });

  it("compounds months to their year, and years to the whole return", () => {
    const series = dailySeries(
      "2023-03-14",
      TODAY,
      (_, index) => Math.exp(index / 2500 + Math.sin(index / 40) / 9) - 1,
    );
    const opening = 1 + series[0].value;
    const rebased = series.map(({ date, value }) => ({ date, value: (1 + value) / opening - 1 }));
    const years = monthlyReturns(rebased, { today: TODAY });

    expect(years.map((item) => item.year)).toEqual([2026, 2025, 2024, 2023]);
    for (const { months, total } of years) {
      const compounded = months.reduce((factor, month) => factor * (1 + (month?.value ?? 0)), 1);
      expect(compounded - 1).toBeCloseTo(total?.value ?? NaN, 10);
    }
    const whole = years.reduce((factor, { total }) => factor * (1 + (total?.value ?? NaN)), 1);
    expect(whole - 1).toBeCloseTo(rebased[rebased.length - 1].value, 10);
  });

  it("leaves out the days before money came in", () => {
    const series = dailySeries("2021-01-10", "2022-02-28", (date) =>
      date <= "2021-12-15" ? 0 : 0.05,
    );
    const years = monthlyReturns(series, { start: "2021-12-15", today: TODAY });

    expect(year(years, 2021).months.slice(0, 11)).toEqual(Array(11).fill(null));
    expect(year(years, 2021).months[11]).toEqual({
      value: expect.closeTo(0.05, 12),
      partial: true,
    });
  });

  it("has no return for a first month with a single close", () => {
    const years = monthlyReturns(
      dailySeries("2025-06-30", "2025-08-31", (_, i) => i / 1000),
      {
        today: TODAY,
      },
    );

    const { months } = year(years, 2025);
    expect(months[5]).toBeNull();
    // July is measured from June's last close, so it is a whole month.
    expect(months[6]?.partial).toBe(false);
  });

  it("drops a first year whose only close is its last day", () => {
    const years = monthlyReturns(
      dailySeries("2024-12-31", "2025-12-31", (_, i) => i / 1000),
      {
        today: TODAY,
      },
    );

    expect(years.map((item) => item.year)).toEqual([2025]);
    expect(years[0].total?.partial).toBe(false);
  });

  it("marks the first and current months, and their years, as partial", () => {
    const years = monthlyReturns(
      dailySeries("2024-03-01", TODAY, (_, i) => i / 5000),
      {
        today: TODAY,
      },
    );

    // From the close of 1 March: the first day's move is not in the month.
    expect(year(years, 2024).months[2]?.partial).toBe(true);
    expect(year(years, 2024).months[3]?.partial).toBe(false);
    expect(year(years, 2024).total?.partial).toBe(true);
    expect(year(years, 2025).total?.partial).toBe(false);
    // 30 November is November's last day, and it is not over yet.
    expect(year(years, 2026).months[10]?.partial).toBe(true);
    expect(year(years, 2026).months[9]?.partial).toBe(false);
    expect(year(years, 2026).total?.partial).toBe(true);
  });

  it("marks a month whose closes stop early as partial", () => {
    const years = monthlyReturns(
      dailySeries("2024-12-31", "2025-10-20", (_, i) => i / 5000),
      {
        today: TODAY,
      },
    );

    expect(year(years, 2025).months[9]?.partial).toBe(true);
    expect(year(years, 2025).months[8]?.partial).toBe(false);
  });

  it("keeps a month with no change as a real zero", () => {
    const years = monthlyReturns(
      dailySeries("2024-12-31", "2025-02-28", () => 0),
      { today: TODAY },
    );

    expect(year(years, 2025).months[0]).toEqual({ value: 0, partial: false });
  });

  // 1 + 0.0105 - 1 is 0.010499…, which would show as 1.0 %, not the engine's 1.1 %.
  it.each([0.0105, -0.0105])("keeps a return of %d exact", (value) => {
    const years = monthlyReturns(
      [
        { date: "2024-12-31", value: 0 },
        { date: "2025-01-31", value },
      ],
      { today: TODAY },
    );

    expect(year(years, 2025).months[0]?.value).toBe(value);
    expect(year(years, 2025).total?.value).toBe(value);
  });

  it("has no return after everything was lost", () => {
    const series = dailySeries("2024-12-31", "2026-02-28", (date) =>
      date < "2025-03-10" ? 0.1 : -1,
    );
    const years = monthlyReturns(series, { today: TODAY });

    expect(year(years, 2025).months[2]?.value).toBe(-1);
    expect(year(years, 2025).months[3]).toBeNull();
    expect(year(years, 2025).total?.value).toBe(-1);
    expect(year(years, 2026)).toEqual({ year: 2026, months: Array(12).fill(null), total: null });
  });

  it("reads closes in any order, and as text", () => {
    const years = monthlyReturns(
      [
        { date: "2025-02-28", value: "0.21" as unknown as number },
        { date: "2024-12-31", value: "0" as unknown as number },
        { date: "2025-01-31", value: "0.1" as unknown as number },
      ],
      { today: TODAY },
    );

    expect(year(years, 2025).months[1]?.value).toBeCloseTo(0.1, 12);
  });

  it("has nothing to show for fewer than two closes", () => {
    expect(monthlyReturns([], { today: TODAY })).toEqual([]);
    expect(monthlyReturns([{ date: "2025-01-31", value: 0 }], { today: TODAY })).toEqual([]);
  });
});

describe("monthlyReturnScale", () => {
  const yearsOf = (...values: number[]): YearReturns[] => [
    {
      year: 2025,
      months: values.map((value) => ({ value, partial: false })),
      total: { value: 0, partial: false },
    },
  ];

  it("reaches the largest month when none stands far apart", () => {
    expect(
      monthlyReturnScale(
        yearsOf(0.01, -0.02, 0.03, 0.02, -0.04, 0.05, 0.01, 0.02, -0.03, 0.04, 0.02, -0.06),
      ),
    ).toBeCloseTo(0.06, 12);
  });

  it("is not stretched by one extreme month", () => {
    const scale = monthlyReturnScale(
      yearsOf(0.01, -0.02, 0.03, 0.02, -0.04, 0.05, 0.01, 0.02, -0.03, 0.04, 0.02, 5.5657),
    );

    expect(scale).toBeGreaterThanOrEqual(0.05);
    expect(scale).toBeLessThanOrEqual(0.1);
  });

  it("ignores months with no change when it looks for extremes", () => {
    const still = Array<number>(40).fill(0);
    const moving = [0.04, -0.05, 0.03, 0.06, -0.04, 0.05, 0.02, -0.06, 0.05, 0.04, 0.03, -0.05];

    expect(monthlyReturnScale(yearsOf(...still, ...moving))).toBeCloseTo(0.06, 12);
  });

  it("caps nothing with too few months to tell", () => {
    expect(monthlyReturnScale(yearsOf(0.001, 0.03))).toBeCloseTo(0.03, 12);
  });

  it("is 0 when nothing moved", () => {
    expect(monthlyReturnScale(yearsOf(0, 0))).toBe(0);
    expect(monthlyReturnScale([])).toBe(0);
  });
});

describe("yearBarScale", () => {
  const yearOf = (...values: (number | null)[]): YearReturns => ({
    year: 2008,
    months: values.map((value) => (value == null ? null : { value, partial: false })),
    total: { value: 0, partial: false },
  });

  it("reaches a calm year's own largest month", () => {
    expect(
      yearBarScale(yearOf(0.03, 0.023, -0.029, 0.052, -0.005, 0.01, 0.006, 0.006, 0.027, -0.025)),
    ).toBeCloseTo(0.052, 12);
  });

  it("shows a crash in full", () => {
    const crash = [
      -0.001, 0.009, 0.015, 0.012, 0.031, 0.052, -0.056, 0.006, -0.2, -0.193, -0.087, -0.083,
    ];

    expect(yearBarScale(yearOf(...crash))).toBeCloseTo(0.2, 12);
  });

  it("is not stretched by one month far beyond the next largest", () => {
    expect(
      yearBarScale(
        yearOf(0.02, -0.02, 0.03, 0.02, -0.03, 0.04, 0.01, 0.02, -0.02, 0.03, 0.02, 5.5),
      ),
    ).toBeCloseTo(0.12, 12);
  });

  it("caps nothing in a year with only a few months", () => {
    expect(yearBarScale(yearOf(null, null, 0.001, 0.029))).toBeCloseTo(0.029, 12);
  });

  it("is 0 when nothing moved", () => {
    expect(yearBarScale(yearOf(0, 0, null))).toBe(0);
  });
});
