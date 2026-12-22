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
    await updateSettings({ accountOrder: mergeAccountOrder([...saved, ...unsaved], reordered) });
  };

  return { rankOf, saveOrder };
}
