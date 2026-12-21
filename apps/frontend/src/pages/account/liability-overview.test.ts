import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import {
  hasBalanceInPeriod,
  otherBalanceCurrencies,
  owedByDay,
  periodSeries,
} from "./liability-overview";

function row(
  date: string,
  cashBalance: string | null,
  cashBalanceCurrency = "CAD",
): ActivityDetails {
  return { date, cashBalance, cashBalanceCurrency } as unknown as ActivityDetails;
}

const owedOn = (points: ReturnType<typeof owedByDay>, date: string) =>
  points.find((point) => point.date === date)?.totalValue;

describe("owedByDay", () => {
  it("turns the running card balance into the amount owed at the end of each day, a credit balance below zero", () => {
    const points = owedByDay(
      [
        row("2026-11-13T05:00:00Z", "-40.00"),
        row("2026-11-17T05:00:00Z", "-35.50"),
        row("2026-11-25T05:00:00Z", "-90.25"),
        row("2026-11-28T05:00:00Z", "-92.00"),
        row("2026-11-28T05:00:00Z", "-88.75"),
        row("2026-11-29T05:00:00Z", null),
        row("2026-11-30T05:00:00Z", "12.00"),
      ],
      "CAD",
      "UTC",
    );

    // One point per day from the first activity to the last; quiet days carry the balance.
    expect(points).toHaveLength(18);
    expect(points[0].date).toBe("2026-11-13");
    expect(points.at(-1)?.date).toBe("2026-11-30");
    expect(owedOn(points, "2026-11-13")).toBe(40);
    expect(owedOn(points, "2026-11-16")).toBe(40);
    expect(owedOn(points, "2026-11-17")).toBe(35.5);
    expect(owedOn(points, "2026-11-25")).toBe(90.25);
    expect(owedOn(points, "2026-11-28")).toBe(88.75);
    expect(owedOn(points, "2026-11-29")).toBe(88.75);
    expect(owedOn(points, "2026-11-30")).toBe(-12);
    expect(points[0].currency).toBe("CAD");
  });

  it("assigns each activity to its day in the app timezone", () => {
    // 02:00 UTC on Apr 2 is still Apr 1 in Toronto.
    const points = owedByDay([row("2026-04-02T02:00:00Z", "-10")], "CAD", "America/Toronto");
    expect(points.map((point) => point.date)).toEqual(["2026-04-01"]);
  });

  it("leaves out running balances kept in another currency", () => {
    const points = owedByDay(
      [row("2026-11-13T12:00:00Z", "-100"), row("2026-11-13T13:00:00Z", "-10", "USD")],
      "CAD",
      "UTC",
    );
    expect(owedOn(points, "2026-11-13")).toBe(100);
  });

  it("names the other currencies the card keeps a balance in", () => {
    const activities = [
      row("2026-11-13T12:00:00Z", "-100"),
      row("2026-11-14T12:00:00Z", "-10", "USD"),
      row("2026-11-15T12:00:00Z", "0", "USD"),
      row("2026-11-16T12:00:00Z", null, "EUR"),
    ];
    expect(otherBalanceCurrencies(activities, "CAD")).toEqual(["USD"]);
    expect(otherBalanceCurrencies([activities[0]], "CAD")).toEqual([]);
  });
});

describe("periodSeries", () => {
  const point = (date: string, totalValue: number) => ({
    date,
    totalValue,
    netContribution: 0,
    currency: "CAD",
  });
  const history = ["01", "02", "03", "04", "05", "06", "07", "08", "09", "10"].map((day, i) =>
    point(`2026-11-${day}`, (i + 1) * 10),
  );

  it("lists the period's first day once and opens with the balance carried into it", () => {
    const { points, opening } = periodSeries(history, {
      from: "2026-11-05",
      end: "2026-11-10",
      startsFromNothing: true,
    });
    expect(points.map((p) => p.date)).toEqual([
      "2026-11-05",
      "2026-11-06",
      "2026-11-07",
      "2026-11-08",
      "2026-11-09",
      "2026-11-10",
    ]);
    expect(opening).toBe(40);
  });

  it("opens at zero when the card's history starts inside the period", () => {
    const { points, opening } = periodSeries(history, {
      from: "2026-10-01",
      end: "2026-11-10",
      startsFromNothing: true,
    });
    expect(points[0]).toMatchObject({ date: "2026-10-01", totalValue: 0 });
    expect(points.filter((p) => p.date === "2026-10-01")).toHaveLength(1);
    expect(opening).toBe(0);
  });

  it("counts a balance repaid on the period's first day", () => {
    const repaid = [point("2026-11-01", 25), point("2026-11-05", 0)];
    const period = { from: "2026-11-05", end: "2026-11-10", startsFromNothing: true };
    expect(periodSeries(repaid, period).points.every((p) => p.totalValue === 0)).toBe(true);
    expect(hasBalanceInPeriod(repaid, period)).toBe(true);
    expect(hasBalanceInPeriod(repaid, { ...period, from: "2026-11-06" })).toBe(false);
    expect(hasBalanceInPeriod([], period)).toBe(false);
  });

  it("carries the last balance out to the period end", () => {
    const { points } = periodSeries(history, {
      from: "2026-11-08",
      end: "2026-11-12",
      startsFromNothing: false,
    });
    expect(points.at(-1)).toMatchObject({ date: "2026-11-12", totalValue: 100 });
  });

  it("has one point per calendar day over the whole period, quiet days included", () => {
    const { points } = periodSeries([point("2026-11-20", 40), point("2026-11-21", 60)], {
      from: "2026-10-15",
      end: "2026-12-10",
      startsFromNothing: true,
    });
    expect(points).toHaveLength(57);
    expect(new Set(points.map((p) => p.date)).size).toBe(57);
    const on = (date: string) => points.find((p) => p.date === date)?.totalValue;
    expect(on("2026-11-19")).toBe(0);
    expect(on("2026-11-20")).toBe(40);
    expect(on("2026-12-09")).toBe(60);
  });
});
