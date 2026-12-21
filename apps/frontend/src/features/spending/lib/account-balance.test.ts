import { expect, it } from "vitest";

import type { AccountValuation } from "@/lib/types";

import { accountBalance, creditCardState, totalBalance } from "./account-balance";

const valuation = (values: Partial<AccountValuation>) =>
  ({
    totalValue: -900,
    totalValueBase: -650,
    baseCurrency: "USD",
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
  expect(accountBalance(undefined, "USD")).toEqual({ value: 0, baseValue: 0 });
});

it("gives a balance in the account's and the base currency", () => {
  expect(accountBalance(valuation({}), "USD")).toEqual({ value: -900, baseValue: -650 });
});

// What a missing rate leaves out can be a charge, so the rest is not what is owed.
it.each([0, 0.72])("does not pass off an incomplete balance (base rate %s)", (fxRateToBase) => {
  expect(accountBalance(valuation({ fxRateToBase, valueStatus: "unavailable" }), "USD")).toEqual(
    {},
  );
});

it("leaves out a base value from before the base currency changed", () => {
  expect(accountBalance(valuation({}), "EUR")).toEqual({ value: -900, baseValue: undefined });
});

it("totals a group only when every balance is known", () => {
  expect(totalBalance([{ baseValue: -650 }, { baseValue: 45 }])).toBe(-605);
  expect(totalBalance([{ baseValue: -650 }, { value: -900 }])).toBeUndefined();
});
