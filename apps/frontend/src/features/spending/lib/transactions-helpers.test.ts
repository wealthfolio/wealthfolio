import { describe, expect, it } from "vitest";

import type { CashActivity } from "../types/cash-activity";
import {
  getTransactionDisplay,
  getTransferLinkStatus,
  groupRowsByDay,
  hasPayee,
  netSummary,
  isTransferCashActivity,
  toRowVM,
} from "./transactions-helpers";

function cashActivity(overrides: Partial<CashActivity>): CashActivity {
  return {
    id: "activity-1",
    activityType: "WITHDRAWAL",
    activityDate: "2026-01-01T00:00:00.000Z",
    accountId: "account-1",
    amount: "100",
    currency: "USD",
    cashFlowBucket: "neutral",
    assignments: [],
    splits: [],
    isUserModified: false,
    needsReview: false,
    netAmount: 0,
    status: "POSTED",
    createdAt: "2026-01-01T00:00:00.000Z",
    updatedAt: "2026-01-01T00:00:00.000Z",
    ...overrides,
  } as CashActivity;
}

describe("spending transaction helpers", () => {
  it("treats activity type overrides as transfer rows", () => {
    const activity = cashActivity({
      activityTypeOverride: "TRANSFER_OUT",
      transferLinkStatus: "unlinked",
    });

    expect(isTransferCashActivity(activity)).toBe(true);
    expect(getTransferLinkStatus(activity)).toBe("unlinked");
  });

  it("gives no payee to a linked transfer leg, also one into savings", () => {
    const transfer = (cashFlowBucket: CashActivity["cashFlowBucket"], sourceGroupId?: string) =>
      cashActivity({ activityType: "TRANSFER_OUT", cashFlowBucket, sourceGroupId });

    expect(hasPayee(transfer("neutral", "group-1"))).toBe(false);
    expect(hasPayee(transfer("saving", "group-1"))).toBe(false);
    expect(hasPayee(transfer("saving"))).toBe(true);
    expect(hasPayee(transfer("spending"))).toBe(true);
  });

  it("does not expose transfer link status for non-transfer effective types", () => {
    expect(getTransferLinkStatus(cashActivity({ sourceGroupId: "group-1" }))).toBeNull();
  });

  it("prefers split display state over a single category assignment", () => {
    const activity = cashActivity({
      cashFlowBucket: "spending",
      assignments: [
        {
          id: "assignment-1",
          activityId: "activity-1",
          taxonomyId: "spending_categories",
          categoryId: "groceries",
          weight: 10_000,
          source: "manual",
          createdAt: "2026-01-01T00:00:00.000Z",
          updatedAt: "2026-01-01T00:00:00.000Z",
        },
      ],
      splits: [
        {
          id: "split-1",
          activityId: "activity-1",
          taxonomyId: "spending_categories",
          categoryId: "groceries",
          amount: "80.00",
          note: null,
          sortOrder: 0,
          createdAt: "2026-01-01T00:00:00.000Z",
          updatedAt: "2026-01-01T00:00:00.000Z",
        },
        {
          id: "split-2",
          activityId: "activity-1",
          taxonomyId: "spending_categories",
          categoryId: "household",
          amount: "40.00",
          note: null,
          sortOrder: 1,
          createdAt: "2026-01-01T00:00:00.000Z",
          updatedAt: "2026-01-01T00:00:00.000Z",
        },
      ],
    });

    const row = toRowVM(
      activity,
      new Map([
        [
          "groceries",
          {
            id: "groceries",
            taxonomyId: "spending_categories",
            name: "Groceries",
            key: "groceries",
            color: "#4385be",
            sortOrder: 1,
            createdAt: "2026-01-01T00:00:00.000Z",
            updatedAt: "2026-01-01T00:00:00.000Z",
          },
        ],
      ]),
    );

    expect(row.category).toBeNull();
    expect(row.splitCount).toBe(2);
  });
});

describe("groupRowsByDay", () => {
  function row(overrides: Partial<CashActivity>) {
    return toRowVM(cashActivity(overrides), new Map());
  }

  it("buckets rows by zoned day and keeps incoming order", () => {
    const groups = groupRowsByDay(
      [
        row({ id: "a", activityDate: "2026-06-07T02:00:00.000Z" }),
        row({ id: "b", activityDate: "2026-06-06T18:00:00.000Z" }),
        row({ id: "c", activityDate: "2026-06-06T12:00:00.000Z" }),
      ],
      "America/New_York",
    );

    // 2026-06-07T02:00Z is still Jun 6 in New York, so all three land together.
    expect(groups.map((g) => g.key)).toEqual(["2026-06-06"]);
    expect(groups[0].items.map((r) => r.activity.id)).toEqual(["a", "b", "c"]);
  });

  it("nets outflows against income for a single-currency day", () => {
    const groups = groupRowsByDay(
      [
        row({ id: "a", cashFlowBucket: "spending", amount: "60", netAmount: -60 }),
        row({ id: "b", cashFlowBucket: "income", amount: "200", netAmount: 200 }),
      ],
      undefined,
    );

    expect(groups[0].net).toEqual({ amount: 140, currency: "USD" });
  });

  it("returns no net when a day mixes currencies", () => {
    const groups = groupRowsByDay(
      [
        row({ id: "a", cashFlowBucket: "spending", amount: "60", currency: "USD", netAmount: -60 }),
        row({ id: "b", cashFlowBucket: "spending", amount: "40", currency: "EUR", netAmount: -40 }),
      ],
      undefined,
    );

    expect(groups[0].net).toBeNull();
  });

  it("ignores neutral rows when deciding whether a day is single-currency", () => {
    const groups = groupRowsByDay(
      [
        row({ id: "a", cashFlowBucket: "spending", amount: "60", currency: "USD", netAmount: -60 }),
        // Moves no cash, so it neither contributes nor makes the day mixed.
        row({ id: "b", cashFlowBucket: "neutral", amount: "500", currency: "EUR", netAmount: 0 }),
      ],
      undefined,
    );

    expect(groups[0].net).toEqual({ amount: -60, currency: "USD" });
  });

  it("has no net for a day of only neutral rows", () => {
    const groups = groupRowsByDay([row({ id: "a", cashFlowBucket: "neutral" })], undefined);

    expect(groups[0].net).toBeNull();
  });
});

describe("netSummary", () => {
  function row(overrides: Partial<CashActivity>) {
    return toRowVM(cashActivity(overrides), new Map());
  }

  it("nets outflows against income within one currency", () => {
    expect(
      netSummary([
        row({ id: "a", cashFlowBucket: "spending", amount: "60", netAmount: -60 }),
        row({ id: "b", cashFlowBucket: "spending", amount: "40", netAmount: -40 }),
        row({ id: "c", cashFlowBucket: "income", amount: "250", netAmount: 250 }),
      ]).byCurrency,
    ).toEqual([{ currency: "USD", amount: 150 }]);
  });

  it("reports one total per currency instead of converting", () => {
    const totals = netSummary([
      row({ id: "a", cashFlowBucket: "spending", amount: "60", currency: "USD", netAmount: -60 }),
      row({ id: "b", cashFlowBucket: "spending", amount: "40", currency: "EUR", netAmount: -40 }),
      row({ id: "c", cashFlowBucket: "income", amount: "100", currency: "EUR", netAmount: 100 }),
    ]);

    expect(totals.byCurrency).toEqual([
      { currency: "USD", amount: -60 },
      { currency: "EUR", amount: 60 },
    ]);
  });

  it("excludes neutral rows and the currencies they alone would add", () => {
    expect(
      netSummary([
        row({ id: "a", cashFlowBucket: "spending", amount: "60", currency: "USD", netAmount: -60 }),
        row({ id: "b", cashFlowBucket: "neutral", amount: "900", currency: "EUR", netAmount: 0 }),
      ]).byCurrency,
    ).toEqual([{ currency: "USD", amount: -60 }]);
  });

  /**
   * The reported case. A transfer between your own accounts is neither income
   * nor an expense, so it used to be classified neutral and contribute nothing
   * — which made a Transfer In filter total zero, correct by that rule and
   * useless in practice. The net now follows the money, not the bucket.
   */
  it("counts an internal transfer by the direction the money moved", () => {
    const transferIn = row({
      id: "a",
      activityType: "TRANSFER_IN",
      sourceGroupId: "pair-1",
      cashFlowBucket: "neutral",
      amount: "900",
      netAmount: 900,
    });

    expect(getTransactionDisplay(transferIn.activity, undefined).sign).toBe("+");
    expect(netSummary([transferIn]).byCurrency).toEqual([{ currency: "USD", amount: 900 }]);
  });

  it("leaves a row that moved no money unsigned", () => {
    const unposted = row({ id: "a", cashFlowBucket: "spending", amount: "500", netAmount: 0 });

    expect(getTransactionDisplay(unposted.activity, undefined).sign).toBe("");
    expect(netSummary([unposted]).byCurrency).toEqual([]);
  });

  it("drops a currency whose rows cancel out, as the server-side net does", () => {
    expect(
      netSummary([
        row({ id: "a", activityType: "TRANSFER_IN", amount: "900", netAmount: 900 }),
        row({ id: "b", activityType: "TRANSFER_OUT", amount: "900", netAmount: -900 }),
      ]).byCurrency,
    ).toEqual([]);
  });

  it("is empty when nothing contributes", () => {
    expect(netSummary([row({ id: "a", cashFlowBucket: "neutral" })]).byCurrency).toEqual([]);
    expect(netSummary([])).toEqual({ byCurrency: [], converted: null });
  });

  it("converts a mixed selection when every row carries a base amount", () => {
    const summary = netSummary(
      [
        row({
          id: "a",
          cashFlowBucket: "spending",
          amount: "60",
          currency: "USD",
          netAmount: -60,
          netAmountBase: -60,
        }),
        row({
          id: "b",
          cashFlowBucket: "spending",
          amount: "40",
          currency: "EUR",
          netAmount: -40,
          netAmountBase: -80,
        }),
      ],
      "USD",
    );

    expect(summary.converted).toEqual({ currency: "USD", amount: -140 });
  });

  /** Same rule the server applies, so the two readouts cannot disagree. */
  it("withholds the converted figure when a row has no base amount", () => {
    const summary = netSummary(
      [
        row({
          id: "a",
          cashFlowBucket: "spending",
          amount: "60",
          currency: "USD",
          netAmount: -60,
          netAmountBase: -60,
        }),
        row({ id: "b", cashFlowBucket: "spending", amount: "40", currency: "JPY", netAmount: -40 }),
      ],
      "USD",
    );

    expect(summary.converted).toBeNull();
    expect(summary.byCurrency).toHaveLength(2);
  });

  it("withholds the converted figure when a single currency already is the total", () => {
    const summary = netSummary(
      [
        row({
          id: "a",
          cashFlowBucket: "spending",
          amount: "60",
          currency: "EUR",
          netAmount: -60,
          netAmountBase: -66,
        }),
      ],
      "USD",
    );

    expect(summary.converted).toBeNull();
    expect(summary.byCurrency).toEqual([{ currency: "EUR", amount: -60 }]);
  });

  /** Guessing a base currency would label server-converted amounts wrongly. */
  it("withholds the converted figure when the base currency is unknown", () => {
    const summary = netSummary(
      [
        row({
          id: "a",
          cashFlowBucket: "spending",
          amount: "60",
          currency: "USD",
          netAmount: -60,
          netAmountBase: -60,
        }),
        row({
          id: "b",
          cashFlowBucket: "spending",
          amount: "40",
          currency: "EUR",
          netAmount: -40,
          netAmountBase: -80,
        }),
      ],
      undefined,
    );

    expect(summary.converted).toBeNull();
    expect(summary.byCurrency).toHaveLength(2);
  });

  /**
   * The server nets in decimal so its cancellations are exact; f64 leaves dust,
   * which would otherwise surface as a stray "+0.00" pill the server never
   * reports.
   */
  /** Dust scales with magnitude, so a fixed nano-unit bound misses large sums. */
  it("treats dust from large cancelled amounts as zero", () => {
    const summary = netSummary([
      row({ id: "a", cashFlowBucket: "income", amount: "20000000", netAmount: 20_000_000 }),
      row({ id: "b", cashFlowBucket: "income", amount: "0.1", netAmount: 0.1 }),
      row({ id: "c", cashFlowBucket: "spending", amount: "20000000", netAmount: -20_000_000 }),
      row({ id: "d", cashFlowBucket: "spending", amount: "0.1", netAmount: -0.1 }),
    ]);

    expect(summary.byCurrency).toEqual([]);
  });

  it("keeps a genuinely small amount that is not dust", () => {
    const summary = netSummary([
      row({ id: "a", cashFlowBucket: "spending", amount: "0.00000001", netAmount: -1e-8 }),
    ]);

    expect(summary.byCurrency).toEqual([{ currency: "USD", amount: -1e-8 }]);
  });

  /**
   * The same small amount, this time sharing a currency with two large rows
   * that cancel. Judging it against the gross summed rather than against the
   * error actually made would call it dust and drop a real balance.
   */
  it("keeps a small amount that shares a currency with large cancelling rows", () => {
    const summary = netSummary([
      row({ id: "a", cashFlowBucket: "income", amount: "20000000", netAmount: 20_000_000 }),
      row({ id: "b", cashFlowBucket: "spending", amount: "20000000", netAmount: -20_000_000 }),
      row({ id: "c", cashFlowBucket: "income", amount: "0.00000001", netAmount: 1e-8 }),
    ]);

    expect(summary.byCurrency).toEqual([{ currency: "USD", amount: 1e-8 }]);
  });

  /** Summation error grows with the row count; compensating removes it. */
  it("treats dust from thousands of cancelling rows as zero", () => {
    const rows = Array.from({ length: 2000 }, (_, index) =>
      index % 2 === 0
        ? row({ id: `p${index}`, cashFlowBucket: "income", amount: "1234.56", netAmount: 1234.56 })
        : row({
            id: `m${index}`,
            cashFlowBucket: "spending",
            amount: "1234.56",
            netAmount: -1234.56,
          }),
    );

    expect(netSummary(rows).byCurrency).toEqual([]);
  });

  it("treats floating-point dust from cancelled rows as zero", () => {
    const summary = netSummary([
      row({ id: "a", cashFlowBucket: "spending", amount: "0.1", netAmount: 0.1 }),
      row({ id: "b", cashFlowBucket: "spending", amount: "0.2", netAmount: 0.2 }),
      row({ id: "c", cashFlowBucket: "income", amount: "0.3", netAmount: -0.3 }),
    ]);

    expect(summary.byCurrency).toEqual([]);
  });

  it("keeps a cancelled currency out of the converted total, as the server does", () => {
    const summary = netSummary(
      [
        // CAD cancels natively but its per-date conversions do not.
        row({
          id: "a",
          currency: "CAD",
          cashFlowBucket: "income",
          amount: "900",
          netAmount: 900,
          netAmountBase: 700,
        }),
        row({
          id: "b",
          currency: "CAD",
          cashFlowBucket: "spending",
          amount: "900",
          netAmount: -900,
          netAmountBase: -650,
        }),
        row({
          id: "c",
          currency: "USD",
          cashFlowBucket: "spending",
          amount: "60",
          netAmount: -60,
          netAmountBase: -60,
        }),
        row({
          id: "d",
          currency: "EUR",
          cashFlowBucket: "spending",
          amount: "40",
          netAmount: -40,
          netAmountBase: -80,
        }),
      ],
      "USD",
    );

    expect(summary.byCurrency).toEqual([
      { currency: "USD", amount: -60 },
      { currency: "EUR", amount: -40 },
    ]);
    // The CAD residual of +50 must not leak into the headline.
    expect(summary.converted).toEqual({ currency: "USD", amount: -140 });
  });

  it("converts despite an unrated currency that cancels out", () => {
    const summary = netSummary(
      [
        row({ id: "a", currency: "JPY", cashFlowBucket: "income", amount: "900", netAmount: 900 }),
        row({
          id: "b",
          currency: "JPY",
          cashFlowBucket: "spending",
          amount: "900",
          netAmount: -900,
        }),
        row({
          id: "c",
          currency: "USD",
          cashFlowBucket: "spending",
          amount: "60",
          netAmount: -60,
          netAmountBase: -60,
        }),
        row({
          id: "d",
          currency: "EUR",
          cashFlowBucket: "spending",
          amount: "40",
          netAmount: -40,
          netAmountBase: -80,
        }),
      ],
      "USD",
    );

    expect(summary.converted).toEqual({ currency: "USD", amount: -140 });
  });
});

it("keeps old-taxonomy splits visible for explicit repair after a bucket change", () => {
  const row = toRowVM(
    cashActivity({
      cashFlowBucket: "spending",
      splits: [
        {
          id: "old",
          activityId: "activity-1",
          taxonomyId: "income_sources",
          categoryId: "interest",
          amount: "100",
          note: null,
          sortOrder: 0,
          createdAt: "2026-01-01T00:00:00Z",
          updatedAt: "2026-01-01T00:00:00Z",
        },
      ],
    }),
    new Map(),
  );
  expect(row.splitCount).toBe(1);
  expect(row.category).toBeNull();
});
