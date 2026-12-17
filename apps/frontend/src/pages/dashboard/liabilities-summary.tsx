import { liabilityLabelKey, useLiabilities, type LiabilityItem } from "@/hooks/use-liabilities";
import { useSettingsContext } from "@/lib/settings-provider";
import { cn } from "@/lib/utils";
import { PrivacyAmount } from "@wealthfolio/ui";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

const KIND_LABEL_KEYS = {
  creditCard: "dashboard:liabilities.credit_card",
  loan: "dashboard:liabilities.loan",
  borrowing: "dashboard:liabilities.borrowing",
} as const;

function OwedAmount({ value, currency }: { value: number; currency: string }) {
  return (
    <p className="text-base leading-tight font-semibold">
      <PrivacyAmount value={value > 0 ? -value : value} currency={currency} />
    </p>
  );
}

function LiabilityRow({
  item,
  currency,
  isNested,
}: {
  item: LiabilityItem;
  currency: string;
  isNested: boolean;
}) {
  const { t } = useTranslation();
  return (
    <Link
      to={item.path}
      data-testid="liability-row"
      className={cn(
        "flex w-full cursor-pointer items-center justify-between gap-3",
        !isNested &&
          cn(
            cardSurfaceClassName,
            "px-4 py-3 transition-all duration-150 hover:shadow-md md:px-5 md:py-4",
          ),
      )}
    >
      <div className="flex min-w-0 flex-1 flex-col gap-1 md:gap-1.5">
        <h3 dir="auto" className="truncate text-base leading-tight font-semibold rtl:text-right">
          {item.name}
        </h3>
        <p className="text-muted-foreground truncate text-sm">
          {t(liabilityLabelKey(item, KIND_LABEL_KEYS))}
        </p>
      </div>
      <div className="flex shrink-0 items-center gap-2 md:gap-3">
        <div className="flex min-h-[3rem] flex-col items-end justify-center gap-1 md:gap-1.5">
          {item.unavailable ? (
            <p className="text-muted-foreground text-sm">
              {t("dashboard:liabilities.unavailable")}
            </p>
          ) : (
            <>
              <OwedAmount value={item.owed} currency={currency} />
              <p className="text-muted-foreground text-sm">
                {item.owed > 0
                  ? t("dashboard:liabilities.owed")
                  : t("dashboard:liabilities.paid_off")}
              </p>
            </>
          )}
        </div>
        <Icons.ChevronRight className="text-muted-foreground h-5 w-5 shrink-0 rtl:rotate-180" />
      </div>
    </Link>
  );
}

/**
 * Credit cards and loans with what is owed, below the dashboard's accounts. Each row opens
 * the liability's own page, which lists its transactions like a bank account does.
 */
export function LiabilitiesSummary({ grouped }: { grouped: boolean }) {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const {
    items,
    totalOwed,
    currency: netWorthCurrency,
    isLoading,
    isError,
    isIncomplete,
  } = useLiabilities();
  const [isExpanded, setIsExpanded] = useState(false);

  // A failed balance read shows nothing rather than every card as paid off.
  if (isLoading || isError) return null;
  if (items.length === 0) {
    // No liabilities is only certain when every balance was valued.
    if (!isIncomplete) return null;
    return (
      <div
        data-testid="liabilities-group"
        className={cn(cardSurfaceClassName, "flex items-center justify-between gap-3 p-3 md:p-4")}
      >
        <h3 className="truncate text-base leading-tight font-semibold">
          {t("dashboard:liabilities.title")}
        </h3>
        <p className="text-muted-foreground text-sm">{t("dashboard:liabilities.unavailable")}</p>
      </div>
    );
  }
  const currency = netWorthCurrency ?? settings?.baseCurrency ?? "USD";

  if (!grouped) {
    return (
      <>
        {items.map((item) => (
          <LiabilityRow key={item.key} item={item} currency={currency} isNested={false} />
        ))}
      </>
    );
  }

  return (
    <div
      data-testid="liabilities-group"
      className={cn(
        cardSurfaceClassName,
        "overflow-hidden transition-shadow duration-150 hover:shadow-md",
      )}
    >
      <button
        type="button"
        onClick={() => setIsExpanded((open) => !open)}
        aria-expanded={isExpanded}
        className="flex w-full cursor-pointer items-center justify-between gap-3 rounded-lg p-3 text-start md:p-4"
      >
        <div className="flex min-w-0 flex-1 flex-col gap-1 md:gap-1.5">
          <h3 className="truncate text-base leading-tight font-semibold">
            {t("dashboard:liabilities.title")}
          </h3>
          <p className="text-muted-foreground truncate text-sm">
            {t("dashboard:accounts_count", { count: items.length })}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2 md:gap-3">
          <div className="flex min-h-[3rem] flex-col items-end justify-center gap-1 md:gap-1.5">
            {isIncomplete ? (
              <p className="text-muted-foreground text-base font-semibold">
                {t("dashboard:liabilities.unavailable")}
              </p>
            ) : (
              <OwedAmount value={totalOwed} currency={currency} />
            )}
            <p className="text-muted-foreground text-sm">{t("dashboard:liabilities.total_owed")}</p>
          </div>
          <Icons.ChevronDown
            className={cn(
              "text-muted-foreground h-5 w-5 shrink-0 transition-transform duration-200",
              isExpanded && "rotate-180",
            )}
          />
        </div>
      </button>
      {isExpanded && (
        <div className="border-border/50 border-t">
          <div className="divide-border/50 divide-y">
            {items.map((item) => (
              <div key={item.key} className="px-4 py-3 md:px-5 md:py-4">
                <LiabilityRow item={item} currency={currency} isNested />
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
