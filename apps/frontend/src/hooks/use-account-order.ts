import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { getCurrentValuation } from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { accountRanks, mergeAccountOrder } from "@/lib/account-order";
import { AccountPurpose } from "@/lib/constants";
import { useSettingsContext } from "@/lib/settings-provider";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";

/** The user's order for their accounts, which the dashboard and Spending share. */
export function useAccountOrder() {
  const { t } = useTranslation();
  const { settings, updateSettings } = useSettingsContext();
  const { accounts: dashboardAccounts } = useAccounts({
    accountPurpose: AccountPurpose.PERFORMANCE,
  });
  const rankOf = useMemo(() => accountRanks(settings?.accountOrder ?? []), [settings]);

  /** Rejects when the order was not saved, after reporting it. */
  const saveOrder = async (reordered: string[]) => {
    const saved = settings?.accountOrder ?? [];
    const unsaved = dashboardAccounts.map(({ id }) => id).filter((id) => !saved.includes(id));
    // An account without a place comes last. One the list being reordered leaves out
    // gets the place the dashboard gives it, by value, or the others would pass it.
    if (unsaved.some((id) => !reordered.includes(id))) {
      const { accounts } = await getCurrentValuation({
        filter: { type: "accounts", accountIds: unsaved },
        includeAccounts: true,
      }).catch((error: unknown) => {
        toast({
          title: t("settings:settings_update_error_title"),
          description: t("settings:settings_update_error_description"),
          variant: "destructive",
        });
        throw error;
      });
      const values = new Map(accounts.map((v) => [v.accountId, Number(v.totalValueBase)]));
      unsaved.sort((a, b) => (values.get(b) ?? 0) - (values.get(a) ?? 0));
    }
    // The dashboard leaves cards out. They go in last, each after the account above it
    // in the list, so that moving one moves nothing on the dashboard.
    const cards = reordered.filter((id) => !dashboardAccounts.some((a) => a.id === id));
    const withoutCards = (ids: string[]) => ids.filter((id) => !cards.includes(id));
    const accountOrder = mergeAccountOrder(
      withoutCards([...saved, ...unsaved]),
      withoutCards(reordered),
    );
    for (const id of cards) {
      const above = reordered[reordered.indexOf(id) - 1];
      accountOrder.splice(accountOrder.indexOf(above) + 1, 0, id);
    }
    await updateSettings({ accountOrder });
  };

  return { rankOf, saveOrder };
}

/** The user's order for account groups, which the dashboard and Spending share. */
export function useAccountGroupOrder() {
  const { settings, updateSettings } = useSettingsContext();
  const rankOf = useMemo(() => accountRanks(settings?.accountGroupOrder ?? []), [settings]);

  /**
   * Puts the groups given in their new order; groups it leaves out, such as those of
   * another grouping, keep their places. Rejects when the order was not saved.
   */
  const saveOrder = (reordered: string[]) =>
    updateSettings({
      accountGroupOrder: mergeAccountOrder(settings?.accountGroupOrder ?? [], reordered),
    });

  return { rankOf, saveOrder };
}
