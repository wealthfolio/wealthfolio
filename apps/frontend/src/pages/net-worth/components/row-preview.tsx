import { useTranslation } from "react-i18next";

import { CompactAmount } from "@/components/financial/compact-amount";
import { Skeleton } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";

import {
  cardAccountId,
  largestTransactions,
  TransactionRow,
  usePeriodTransactions,
} from "./period-transactions";
import type { SelectedCategory } from "./utils";

/** How many items the expanded row shows before "View all". */
export const PREVIEW_LIMIT = 5;

/**
 * What an expanded breakdown row shows: for a credit card, its largest transactions in the
 * period; for an asset category, its largest items. "View all" opens the full list.
 */
export function RowPreview({
  selected,
  currency,
  dateFrom,
  dateTo,
  onViewAll,
}: {
  selected: SelectedCategory;
  currency: string;
  dateFrom: string | undefined;
  dateTo?: string;
  onViewAll: () => void;
}) {
  const { t } = useTranslation();
  const accountId = selected.isLiability ? cardAccountId(selected.key) : null;
  const {
    data: loadedTransactions,
    isLoading,
    isError,
  } = usePeriodTransactions(accountId ? selected.key : null, dateFrom, dateTo);

  const children = [...selected.children].sort((a, b) => b.value - a.value);
  const transactions = loadedTransactions ?? [];
  const total = accountId ? transactions.length : children.length;
  // Without the list, after a failed load or before it arrives, there is no count to show.
  const isCounted = !accountId || loadedTransactions !== undefined;

  return (
    <div
      className="bg-muted/30 col-span-full mb-2 rounded-md px-3 py-2"
      data-testid="breakdown-row-preview"
    >
      <p className="text-muted-foreground pb-1 text-xs">
        {accountId
          ? t("insights:networth.row_preview.largest_transactions")
          : t("insights:networth.row_preview.largest_items")}
      </p>

      {accountId && isLoading ? (
        <div className="space-y-2 py-1">
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-2/3" />
        </div>
      ) : accountId && isError ? (
        <p className="text-muted-foreground py-1 text-sm">
          {t("insights:networth.row_preview.load_error")}
        </p>
      ) : total === 0 ? (
        <p className="text-muted-foreground py-1 text-sm">
          {t("insights:networth.row_preview.empty")}
        </p>
      ) : (
        <div className="divide-border/40 divide-y">
          {accountId
            ? largestTransactions(transactions, PREVIEW_LIMIT).map((transaction) => (
                <TransactionRow key={transaction.id} transaction={transaction} />
              ))
            : children.slice(0, PREVIEW_LIMIT).map((child, index) => (
                <div
                  key={child.assetId ?? `${child.name}-${index}`}
                  className="flex items-center justify-between gap-3 py-1.5"
                >
                  <span
                    dir="auto"
                    className="text-foreground/90 min-w-0 truncate text-sm rtl:text-right"
                  >
                    {child.name}
                  </span>
                  <span className="text-foreground/90 shrink-0 text-sm tabular-nums">
                    <CompactAmount value={child.value} currency={currency} />
                  </span>
                </div>
              ))}
        </div>
      )}

      {/* An account row keeps "View all" with no transactions: the sheet has its trend. */}
      {(total > 0 || accountId) && (
        <button
          type="button"
          onClick={onViewAll}
          className="text-muted-foreground hover:text-foreground mt-1 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
        >
          {isCounted
            ? t("insights:networth.row_preview.view_all", { count: total })
            : t("dashboard:view_all")}
          <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" aria-hidden />
        </button>
      )}
    </div>
  );
}
