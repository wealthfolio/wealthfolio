import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import { owedByDay } from "./liability-overview";

function row(date: string, cashBalance: string | null): ActivityDetails {
  return { date, cashBalance } as unknown as ActivityDetails;
}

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

    expect(points.map((point) => [point.date, point.totalValue])).toEqual([
      ["2026-11-13", 40],
      ["2026-11-17", 35.5],
      ["2026-11-25", 90.25],
      ["2026-11-28", 88.75],
      ["2026-11-30", -12],
    ]);
    expect(points[0].currency).toBe("CAD");
  });
});
