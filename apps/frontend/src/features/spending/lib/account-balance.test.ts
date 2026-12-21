import { expect, it } from "vitest";

import type { AccountValuation } from "@/lib/types";

import { accountBalance, creditCardState, totalBalance } from "./account-balance";

const valuation = (values: Partial<AccountValuation>) =>
  ({
    totalValue: -900,
    totalValueBase: -650,
    fxRateToBase: 0.72,
    valueStatus: "complete",
    ...values,
  }) as AccountValuation;

it.each([
  [-0.01, "owed"],
  [45, "credit"],
  [0, "paidOff"],
  [-0.0000001, "paidOff"],
])("reads a card balance of %s as %s", (balance, state) => {
  expect(creditCardState(balance)).toBe(state);
});

it("holds nothing before its first transaction", () => {
  expect(accountBalance({ currency: "USD" }, undefined, "USD")).toEqual({ value: 0, baseValue: 0 });
});

it("keeps a foreign card's own balance when its rate is missing", () => {
  expect(
    accountBalance(
      { currency: "CAD" },
      valuation({ totalValueBase: 0, fxRateToBase: 0, valueStatus: "unavailable" }),
      "USD",
    ),
  ).toEqual({ value: -900, baseValue: undefined });
});

it("does not pass off a foreign card's balance that leaves out a charge", () => {
  expect(
    accountBalance(
      { currency: "CAD" },
      valuation({ totalValue: 0, valueStatus: "unavailable" }),
      "USD",
    ),
  ).toEqual({ value: undefined, baseValue: undefined });
});

it("totals a group only when every balance is known", () => {
  expect(totalBalance([{ baseValue: -650 }, { baseValue: 45 }])).toBe(-605);
  expect(totalBalance([{ baseValue: -650 }, { value: -900 }])).toBeUndefined();
});
