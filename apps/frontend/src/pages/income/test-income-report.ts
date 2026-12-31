import type { IncomeReport } from "@/lib/types";

/** A year of KO and cash interest through 2026-06-15, for tests. */
export function testIncomeReport(changes: Partial<IncomeReport> = {}): IncomeReport {
  const item = (assetId: string, received: number, estimated: number) => ({
    assetId,
    symbol: assetId,
    accountId: assetId === "KO" ? "broker" : "savings",
    accountName: assetId === "KO" ? "Broker" : "Savings",
    received,
    estimated,
  });
  return {
    currency: "USD",
    startDate: "2025-06-16",
    endDate: "2026-06-15",
    received: 120,
    dividends: 90,
    interest: 30,
    otherIncome: 0,
    previous: 100,
    growth: 0.2,
    nextYear: 144,
    upcoming: [
      {
        date: "2027-04-01",
        assetId: "KO",
        symbol: "KO",
        name: "Coca-Cola",
        isCash: false,
        amount: 114,
        isEstimate: true,
        exDate: "2027-03-12",
      },
    ],
    shortHistoryCount: 0,
    yieldOnValue: 0.0312,
    yieldOnCost: 0.045,
    holdings: [
      {
        assetId: "KO",
        symbol: "KO",
        name: "Coca-Cola",
        isCash: false,
        received: 90,
        share: 0.75,
        nextYear: 114,
        yieldOnValue: 0.0312,
        yieldOnCost: 0.045,
        isShortHistory: false,
      },
      {
        assetId: "CASH",
        symbol: "CASH",
        name: "Cash",
        isCash: true,
        received: 30,
        share: 0.25,
        nextYear: 30,
        yieldOnValue: null,
        yieldOnCost: null,
        isShortHistory: false,
      },
    ],
    months: [
      { month: "2026-04", received: 60, estimated: 0, previous: 50, items: [item("KO", 60, 0)] },
      {
        month: "2026-06",
        received: 60,
        estimated: 0,
        previous: 50,
        items: [item("KO", 30, 0), item("CASH", 30, 0)],
      },
      { month: "2027-04", received: 0, estimated: 114, previous: 0, items: [item("KO", 0, 114)] },
    ],
    unconvertedCurrencies: [],
    incompleteAccounts: [],
    ...changes,
  };
}
