import { describe, expect, it } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import { toPeriodTransaction } from "./period-transactions";

function activity(overrides: Partial<ActivityDetails>): ActivityDetails {
  return {
    id: "a1",
    date: "2026-05-02T02:00:00Z",
    activityType: "WITHDRAWAL",
    status: "POSTED",
    amount: "10",
    currency: "CAD",
    ...overrides,
  } as unknown as ActivityDetails;
}

const owedChange = (overrides: Partial<ActivityDetails>, isCreditCard = false) =>
  toPeriodTransaction(activity(overrides), isCreditCard)?.owedChange ?? null;

describe("toPeriodTransaction", () => {
  it("counts a purchase as a charge and a payment as a repayment", () => {
    expect(owedChange({ activityType: "WITHDRAWAL", amount: "25" }, true)).toBe(25);
    expect(owedChange({ activityType: "TRANSFER_IN", amount: "25" }, true)).toBe(-25);
  });

  it("treats interest on a card as a charge, and in a margin account as income", () => {
    expect(owedChange({ activityType: "INTEREST", amount: "25" }, true)).toBe(25);
    expect(owedChange({ activityType: "INTEREST", amount: "25" }, false)).toBe(-25);
  });

  it("leaves out rows that move no cash", () => {
    expect(owedChange({ status: "VOID" } as Partial<ActivityDetails>)).toBeNull();
    expect(owedChange({ activityType: "SPLIT", amount: "2" })).toBeNull();
    expect(
      owedChange({ activityType: "SELL", amount: "0", quantity: "1", unitPrice: "10", fee: "10" }),
    ).toBeNull();
    expect(
      owedChange({
        activityType: "DIVIDEND",
        subtype: "DRIP",
        amount: "20.06",
      } as Partial<ActivityDetails>),
    ).toBeNull();
  });

  it("counts only the fee of a security transfer", () => {
    expect(
      owedChange({
        activityType: "TRANSFER_OUT",
        assetId: "asset-1",
        assetSymbol: "VFV",
        quantity: "10",
        unitPrice: "5",
        fee: "1",
        amount: null,
      } as unknown as Partial<ActivityDetails>),
    ).toBe(1);
  });

  it("keeps the activity's full timestamp, so the day is shown in the app timezone", () => {
    expect(toPeriodTransaction(activity({}), true)?.date).toBe("2026-05-02T02:00:00Z");
  });
});
