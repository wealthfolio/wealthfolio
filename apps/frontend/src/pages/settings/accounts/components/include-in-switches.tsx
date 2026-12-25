import { useId } from "react";
import { useTranslation } from "react-i18next";

import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import {
  INCLUDE_IN_PURPOSES,
  isIncludedIn,
  setIncludedInMeta,
  type IncludeInTab,
} from "@/lib/account-meta";
import { accountSupportsPurpose } from "@/lib/constants";
import { Switch } from "@wealthfolio/ui/components/ui/switch";

const TABS: { tab: IncludeInTab; label: string; hint: string }[] = [
  {
    tab: "investments",
    label: "dashboard:tabs.investments",
    hint: "settings:accounts.form_include_in_investments_hint",
  },
  {
    tab: "netWorth",
    label: "dashboard:tabs.net_worth",
    hint: "settings:accounts.form_include_in_net_worth_hint",
  },
  {
    tab: "spending",
    label: "dashboard:tabs.spending",
    hint: "settings:accounts.form_include_in_spending_hint",
  },
];

interface IncludeInSwitchesProps {
  accountType: string;
  meta?: string | null;
  onMetaChange: (meta: string) => void;
}

/** One switch per dashboard tab that can count the account. */
export function IncludeInSwitches({ accountType, meta, onMetaChange }: IncludeInSwitchesProps) {
  const { t } = useTranslation();
  const { isEnabled: isSpendingEnabled } = useSpendingSettings();
  const id = useId();

  const tabs = TABS.filter(
    ({ tab }) =>
      accountSupportsPurpose(accountType, INCLUDE_IN_PURPOSES[tab]) &&
      // The dashboard has no Spending tab while Spending is off.
      (tab !== "spending" || isSpendingEnabled),
  );

  return (
    <div className="grid gap-4">
      {tabs.map(({ tab, label, hint }) => (
        <div key={tab} className="flex items-center justify-between gap-4">
          <label htmlFor={`${id}-${tab}`} className="min-w-0 text-sm">
            {t(label)}
            <span className="text-muted-foreground ms-1 text-xs">{t(hint)}</span>
          </label>
          <Switch
            id={`${id}-${tab}`}
            data-testid={`include-in-${tab}`}
            checked={isIncludedIn(meta, tab)}
            onCheckedChange={(checked) => onMetaChange(setIncludedInMeta(meta, tab, checked))}
          />
        </div>
      ))}
    </div>
  );
}
