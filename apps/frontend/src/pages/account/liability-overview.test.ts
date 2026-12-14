import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import { owedByDay } from "./liability-overview";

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
    );
    expect(owedOn(points, "2026-11-13")).toBe(100);
  });
});
