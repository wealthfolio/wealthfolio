import type { AddonUpdateCheckResult } from "@wealthfolio/addon-sdk";
import { useNumberFormatting } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useTranslation } from "react-i18next";

/** Average and number of ratings. wealthfolio.app sends them once there are enough. */
export function AddonRatingBadge({
  average,
  count,
}: NonNullable<AddonUpdateCheckResult["rating"]>) {
  const { t } = useTranslation();
  const numbers = useNumberFormatting();
  const rating = numbers.formatDecimal(average, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });

  return (
    <span className="text-muted-foreground flex shrink-0 items-center gap-1 text-xs">
      <Icons.Star className="text-warning h-3 w-3" fill="currentColor" aria-hidden="true" />
      <span className="sr-only">{t("settings:addon_rating_stars", { rating })}</span>
      <span className="text-foreground font-medium" aria-hidden="true">
        {rating}
      </span>
      <span>({numbers.formatDecimal(count)})</span>
    </span>
  );
}
