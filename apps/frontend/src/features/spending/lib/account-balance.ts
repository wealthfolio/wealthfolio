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
  account: Pick<Account, "currency">,
  valuation: AccountValuation | undefined,
  baseCurrency: string,
): AccountBalance {
  if (!valuation) return { value: 0, baseValue: 0 };
  const isComplete = isValuationComplete(valuation.valueStatus);
  // A foreign account's own balance stands without a rate to the base currency, which
  // reads as zero. With that rate, something else could not be valued, such as a
  // charge in a third currency, and the balance leaves it out.
  const lacksBaseRate = account.currency !== baseCurrency && Number(valuation.fxRateToBase) === 0;
  return {
    value: isComplete || lacksBaseRate ? Number(valuation.totalValue) : undefined,
    baseValue: isComplete ? Number(valuation.totalValueBase) : undefined,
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
