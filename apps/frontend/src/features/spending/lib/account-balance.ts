import { isValuationComplete } from "@/lib/valuation";
import type { Account, AccountValuation } from "@/lib/types";

import { isCreditCardAccountType } from "./constants";

/** Below the smallest unit any currency shows, such as what rounding leaves behind. */
const NEGLIGIBLE = 0.0005;

export interface AccountBalance {
  /** In the account's currency; undefined when it is not known. */
  value?: number;
  /** In the base currency; undefined when it is not known. */
  baseValue?: number;
}

export type BalanceState = "owed" | "credit" | "paidOff";

/** What a card's balance means to its holder. A balance owed is negative. */
export function creditCardState(balance: number): BalanceState {
  if (Math.abs(balance) < NEGLIGIBLE) return "paidOff";
  return balance < 0 ? "owed" : "credit";
}

/** An account without a daily valuation has no transactions yet, so it holds nothing. */
export function accountBalance(
  valuation: AccountValuation | undefined,
  baseCurrency: string,
): AccountBalance {
  if (!valuation) return { value: 0, baseValue: 0 };
  if (!isValuationComplete(valuation.valueStatus)) return {};
  return {
    value: Number(valuation.totalValue),
    // After the base currency changes, rows keep the old one until recalculated.
    baseValue:
      valuation.baseCurrency === baseCurrency ? Number(valuation.totalValueBase) : undefined,
  };
}

/** What a group holds minus what it owes, or undefined when part of it is not known. */
export function totalBalance(balances: AccountBalance[]): number | undefined {
  let total = 0;
  for (const { baseValue } of balances) {
    if (baseValue === undefined) return undefined;
    total += baseValue;
  }
  return total;
}

export function areAllCreditCards(accounts: Pick<Account, "accountType">[]): boolean {
  return accounts.every((account) => isCreditCardAccountType(account.accountType));
}
