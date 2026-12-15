import { useSettingsContext } from "@/lib/settings-provider";
import { PrivacyAmount } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";

export function ContributionLimitProgressError({ limitAmount }: { limitAmount: number }) {
  const { settings } = useSettingsContext();
  const { t } = useTranslation();

  return (
    <div role="status" className="space-y-1">
      {settings?.baseCurrency && (
        <div className="flex items-baseline gap-2">
          <span className="text-muted-foreground text-sm">
            {t("settings:limits_form_limit_amount_label")}
          </span>
          <PrivacyAmount value={limitAmount} currency={settings.baseCurrency} />
        </div>
      )}
      <p className="text-muted-foreground text-xs">
        {t("common:notifications.error_calculating_deposits")}
      </p>
    </div>
  );
}
