import { useHoldings } from "@/hooks/use-holdings";
import { managedHoldings } from "@/lib/managed-account";
import type { Account } from "@/lib/types";
import { useMemo } from "react";

/** Manually priced holdings per managed account id. */
export function useManagedHoldingsByAccount(accounts: Account[], enabled = true) {
  const { holdings: allHoldings } = useHoldings({ type: "all" }, { enabled });
  return useMemo(
    () =>
      new Map(
        accounts.map((account) => [
          account.id,
          managedHoldings(allHoldings, account.id, account.currency),
        ]),
      ),
    [accounts, allHoldings],
  );
}

/** Manually priced holdings of one managed account (account page), or null. */
export function useManagedAccountHoldings(account: Account | undefined) {
  const { holdings: allHoldings } = useHoldings({ type: "all" });
  return useMemo(
    () => (account ? managedHoldings(allHoldings, account.id, account.currency) : null),
    [allHoldings, account],
  );
}
