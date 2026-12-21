import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ActivityDetails } from "@/lib/types";

import {
  largestTransactions,
  toPeriodTransaction,
  withComparableChanges,
  type PeriodTransaction,
} from "./period-transactions";

const getExchangeRatesForDates = vi.hoisted(() => vi.fn());
vi.mock("@/adapters", () => ({ getExchangeRatesForDates, searchActivities: vi.fn() }));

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

describe("largestTransactions", () => {
  const transaction = (id: string, owedChange: number, currency: string): PeriodTransaction => ({
    id,
    date: "2026-05-02T02:00:00Z",
    description: id,
    owedChange,
    currency,
    comparableChange: owedChange,
  });
  const yen = ["y1", "y2", "y3", "y4", "y5"].map((id) => transaction(id, 1000, "JPY"));

  beforeEach(() => {
    getExchangeRatesForDates.mockReset();
  });

  it("ranks amounts in several currencies by their converted size and keeps the native amount", async () => {
    getExchangeRatesForDates.mockResolvedValue([
      { fromCurrency: "USD", toCurrency: "JPY", date: "2026-05-31", rate: 150, error: null },
    ]);
    const ranked = largestTransactions(
      await withComparableChanges([...yen, transaction("usd", 100, "USD")], "2026-05-31"),
      5,
    );
    expect(ranked[0]).toMatchObject({ id: "usd", owedChange: 100, currency: "USD" });
    expect(getExchangeRatesForDates).toHaveBeenCalledWith([
      { fromCurrency: "USD", toCurrency: "JPY", date: "2026-05-31" },
    ]);
  });

  it("asks for no rate in one currency, and keeps every row when the lookup fails", async () => {
    expect(await withComparableChanges(yen, "2026-05-31")).toBe(yen);
    expect(getExchangeRatesForDates).not.toHaveBeenCalled();

    getExchangeRatesForDates.mockRejectedValue(new Error("offline"));
    const rows = await withComparableChanges(
      [...yen, transaction("usd", 100, "USD")],
      "2026-05-31",
    );
    expect(rows).toHaveLength(6);
  });
});
