import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { liabilityLabelKey, useLiabilities } from "@/hooks/use-liabilities";
import { useSettingsContext } from "@/lib/settings-provider";
import { Icons, PrivacyAmount, Skeleton, useDateFormatting } from "@wealthfolio/ui";

import type { Palette } from "../lib/theme";

const KIND_LABEL_KEYS = {
  creditCard: "spending:obligationsCard.creditCard",
  loan: "spending:obligationsCard.loan",
  borrowing: "spending:obligationsCard.borrowing",
} as const;

const CARD_CLASS = "border-border/40 bg-card/70 rounded-xl border p-4 backdrop-blur-xl md:p-5";

/**
 * What is owed on each credit card, loan and account borrowed against (margin, credit line)
 * at the end of the selected period: today for the current period, the period's last day for
 * a past one. Each row opens the liability's own page, where its transactions are listed like
 * a bank account's.
 */
export function ObligationsCard({
  theme,
  currency,
  periodEndDate,
}: {
  theme: Palette;
  currency: string;
  /** Last day of the selected period (YYYY-MM-DD). */
  periodEndDate?: string;
}) {
  const { t } = useTranslation();
  const dateFormatting = useDateFormatting();
  const { settings } = useSettingsContext();
  const todayKey = formatZonedDateKey(new Date(), settings?.timezone?.trim() || undefined);
  const endKey = periodEndDate?.slice(0, 10);
  const asOf = endKey && endKey < todayKey ? endKey : undefined;
  const {
    items,
    totalOwed,
    currency: netWorthCurrency,
    isLoading,
    isError,
    isIncomplete,
  } = useLiabilities({ asOf });
  const displayCurrency = netWorthCurrency ?? currency;

  const header = (subtitle: string) => (
    <div className="flex items-center gap-2">
      <Icons.CreditCard className="h-4 w-4 shrink-0" style={{ color: theme.deep }} />
      <div className="min-w-0 flex-1">
        <div className="text-foreground text-sm font-semibold">
          {t("spending:obligationsCard.title")}
        </div>
        <div className="text-muted-foreground/70 text-2xs">{subtitle}</div>
      </div>
      {items.length > 0 && !isError && (
        <div className="text-end">
          <div className="text-foreground text-sm font-semibold tabular-nums">
            {isIncomplete ? (
              t("spending:obligationsCard.unavailable")
            ) : (
              <PrivacyAmount value={totalOwed} currency={displayCurrency} />
            )}
          </div>
          <div className="text-muted-foreground/70 text-2xs">
            {t("spending:obligationsCard.totalOwed")}
          </div>
        </div>
      )}
    </div>
  );

  if (isLoading) {
    return (
      <div className={CARD_CLASS}>
        <div className="flex items-center gap-2">
          <Skeleton className="h-4 w-4 rounded-full" />
          <div className="flex-1 space-y-1.5">
            <Skeleton className="h-4 w-24" />
            <Skeleton className="h-3 w-32" />
          </div>
        </div>
        <div className="mt-4 space-y-2">
          <Skeleton className="h-3 w-full" />
          <Skeleton className="h-3 w-2/3" />
        </div>
      </div>
    );
  }

  const subtitle = asOf
    ? t("spending:obligationsCard.owedOn", { date: dateFormatting.formatCalendarDate(asOf) })
    : t("spending:obligationsCard.owedToday");

  if (isError) {
    return (
      <div data-testid="obligations-card" className={CARD_CLASS}>
        {header(subtitle)}
        <div className="text-muted-foreground/80 mt-3 text-xs leading-snug">
          {t("spending:obligationsCard.loadError")}
        </div>
      </div>
    );
  }

  if (items.length === 0 && isIncomplete) {
    // An incomplete balance sheet cannot show that nothing was owed.
    return (
      <div data-testid="obligations-card" className={CARD_CLASS}>
        {header(subtitle)}
        <div className="text-muted-foreground/80 mt-3 text-xs leading-snug">
          {t("spending:obligationsCard.incomplete")}
        </div>
      </div>
    );
  }

  if (items.length === 0) {
    // Nothing owed in a past period is worth saying; today it means no liabilities at all.
    if (!asOf) return null;
    return (
      <div data-testid="obligations-card" className={CARD_CLASS}>
        {header(subtitle)}
        <div className="text-muted-foreground/80 mt-3 text-xs leading-snug">
          {t("spending:obligationsCard.nothingOwed")}
        </div>
      </div>
    );
  }

  return (
    <div data-testid="obligations-card" className={CARD_CLASS}>
      {header(subtitle)}
      <ul className="divide-border/40 -mx-2 mt-3 divide-y">
        {items.map((item) => (
          <li key={item.key}>
            <Link
              to={item.path}
              className="hover:bg-muted/40 flex items-center gap-2 rounded-md px-2 py-2 text-sm transition-colors"
            >
              <span className="min-w-0 flex-1">
                <span dir="auto" className="text-foreground block truncate rtl:text-right">
                  {item.name}
                </span>
                <span className="text-muted-foreground/80 text-2xs block">
                  {t(liabilityLabelKey(item, KIND_LABEL_KEYS))}
                </span>
              </span>
              <span className="shrink-0 text-end tabular-nums">
                {item.unavailable ? (
                  <span className="text-muted-foreground text-xs">
                    {t("spending:obligationsCard.unavailable")}
                  </span>
                ) : item.owed > 0 ? (
                  <PrivacyAmount value={item.owed} currency={displayCurrency} />
                ) : (
                  <span className="text-muted-foreground text-xs">
                    {t("spending:obligationsCard.paidOff")}
                  </span>
                )}
              </span>
              <Icons.ChevronRight className="text-muted-foreground h-4 w-4 shrink-0 rtl:rotate-180" />
            </Link>
          </li>
        ))}
      </ul>
    </div>
  );
}
