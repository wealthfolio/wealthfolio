import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import {
  Button,
  Icons,
  Sheet,
  SheetClose,
  SheetContent,
  SheetHeader,
  SheetTitle,
  Skeleton,
  useDateFormatting,
} from "@wealthfolio/ui";

import { useSettingsContext } from "@/lib/settings-provider";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { cn } from "@/lib/utils";

import { usePayeeIndex, usePayeeUsage } from "../../../hooks/use-payees";
import { useSpendingInsight } from "../../../hooks/use-spending-insight";
import { useSubscriptionText } from "../../../hooks/use-subscription-text";
import type { ReportsRange } from "../../../lib/reports-period";
import {
  addCalendarMonths,
  formatZonedDateKey,
  getZonedDateParts,
  zonedCalendarDateBoundaryToDate,
} from "../../../lib/timezone";
import type { PayeeInsight } from "../../../types/insight";
import type { Payee } from "../../../types/payee";
import { CategoryIconTile } from "../../category-chips";
import { PayeeAvatar } from "../../payee-avatar";
import { PayeeDeleteDialog } from "../../payee-delete-dialog";
import { PayeeMergeDialog } from "../../payee-merge-dialog";
import { PayeeSheet } from "../../payee-sheet";

/** Categories listed, the largest first. */
const TOP_CATEGORIES = 4;

export type PayeeFlow = "spending" | "income";

interface PayeeInsightSheetProps {
  /** The payee's row in Top payees: its total and count in the period. */
  row: PayeeInsight;
  flow: PayeeFlow;
  range: ReportsRange;
  timezone?: string | null;
  onClose: () => void;
}

/**
 * What a payee came to in the period, how it compares, the last twelve
 * months and its categories, read from the same insight as the page with
 * only this payee.
 */
export function PayeeInsightSheet({ row, flow, range, timezone, onClose }: PayeeInsightSheetProps) {
  const { t } = useTranslation();
  const text = useSubscriptionText();
  const { formatCalendarDate } = useDateFormatting();
  const { amount, count } = row;
  const { settings } = useSettingsContext();
  // The payee as it is now: it can be edited from here.
  const index = usePayeeIndex();
  const saved = index?.get(row.payee.id);
  const payee = saved ?? row.payee;
  const [editing, setEditing] = useState(false);
  const [merging, setMerging] = useState<{ source: Payee; target?: Payee }>();
  const [deleting, setDeleting] = useState<Payee>();
  const spending = flow === "spending";
  const payeeIds = useMemo(() => [payee.id], [payee.id]);

  const periodQuery = useSpendingInsight({
    startDate: range.start.toISOString(),
    endDate: range.end.toISOString(),
    compare: "prior",
    payeeIds,
  });
  const { data: period } = periodQuery;
  const year = useMemo(() => {
    const end = getZonedDateParts(range.end, timezone);
    const start = addCalendarMonths({ ...end, day: 1 }, -11);
    return {
      startDate: zonedCalendarDateBoundaryToDate(start, "start", timezone).toISOString(),
      endDate: range.end.toISOString(),
      payeeIds,
    };
  }, [range.end, timezone, payeeIds]);
  const yearQuery = useSpendingInsight(year);
  const { data: lastYear } = yearQuery;
  const usageQuery = usePayeeUsage();
  const { data: usage } = usageQuery;
  // A figure that failed with nothing to show would stay a placeholder.
  const failedQueries = [periodQuery, yearQuery, usageQuery].filter(
    (query) => query.isError && query.data === undefined,
  );
  const yearFailed = yearQuery.isError && lastYear === undefined;
  const usageFailed = usageQuery.isError && usage === undefined;
  const allTime = usage?.get(payee.id);

  const currency = period?.currency ?? lastYear?.currency;
  const money = (value: number) => (currency ? text.money(value, currency) : "—");
  // Usage is in the base currency, so it does not wait for the insights.
  const usageCurrency = settings?.baseCurrency ?? currency;
  const usageMoney = (value: number) => (usageCurrency ? text.money(value, usageCurrency) : "—");
  const delta = spending ? period?.headline.deltaVsPriorPct : null;
  const months = lastYear?.period.months ?? [];
  const byMonth = new Map(
    (lastYear?.byMonth ?? []).map((bucket) => [
      bucket.month,
      spending ? bucket.spent : bucket.income,
    ]),
  );
  const yearTotal = [...byMonth.values()].reduce((sum, value) => sum + value, 0);
  const largest = Math.max(...byMonth.values(), 0);
  const categories = spending
    ? (period?.groups ?? [])
        .flatMap((group) => group.categories)
        .filter((category) => category.spent > 0)
        .sort((a, b) => b.spent - a.spent)
        .slice(0, TOP_CATEGORIES)
    : [];
  const categoryTotal = categories.reduce((sum, category) => sum + category.spent, 0);
  const startKey = formatZonedDateKey(range.start, timezone);
  const endKey = formatZonedDateKey(range.end, timezone);
  const transactions = new URLSearchParams({
    tab: "spending",
    payees: payee.id,
    flows: flow,
    from: startKey,
    to: endKey,
  });

  const dialogs = (
    <>
      {merging && (
        <PayeeMergeDialog
          payee={merging.source}
          targetId={merging.target?.id}
          onClose={() => setMerging(undefined)}
          onMerged={onClose}
        />
      )}
      {deleting && (
        <PayeeDeleteDialog
          payee={deleting}
          onClose={() => setDeleting(undefined)}
          onDeleted={onClose}
        />
      )}
    </>
  );
  // Editing takes the sheet's place, and closing it comes back here.
  if (editing && saved) {
    return (
      <>
        <PayeeSheet
          payee={saved}
          usage={usage ? (allTime ?? null) : undefined}
          baseCurrency={settings?.baseCurrency ?? currency ?? "USD"}
          onClose={() => setEditing(false)}
          onMerge={(source, target) => setMerging({ source, target })}
          onDelete={setDeleting}
        />
        {dialogs}
      </>
    );
  }

  return (
    <Sheet open onOpenChange={(open) => !open && onClose()}>
      <SheetContent
        showCloseButton={false}
        className="flex w-full flex-col gap-0 overflow-hidden p-0 sm:max-w-lg"
      >
        <SheetHeader className="border-b px-6 py-5">
          {/* The close button sits in the row, so it lines up with Edit. */}
          <div className="flex min-w-0 items-center gap-3">
            {saved ? (
              <button
                type="button"
                className="focus-visible:ring-ring shrink-0 rounded-full focus-visible:ring-2 focus-visible:outline-none"
                aria-label={t("spending:payeeInsight.editPayee", { name: payee.name })}
                onClick={() => setEditing(true)}
              >
                <PayeeAvatar payee={payee} className="size-10" />
              </button>
            ) : (
              <PayeeAvatar payee={payee} className="size-10" />
            )}
            <div className="min-w-0 flex-1">
              <SheetTitle className="truncate rtl:text-right" dir="auto">
                {payee.name}
              </SheetTitle>
              <p className="text-muted-foreground text-xs">
                {t(spending ? "spending:cashFlow.spending" : "spending:cashFlow.income")}
              </p>
            </div>
            {saved && (
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                onClick={() => setEditing(true)}
              >
                <Icons.Pencil className="me-1.5 h-3.5 w-3.5" aria-hidden="true" />
                {t("common:edit")}
              </Button>
            )}
            <SheetClose className="focus-visible:outline-ring bg-muted flex shrink-0 cursor-pointer items-center justify-center rounded-full p-2 opacity-70 transition-opacity hover:opacity-100 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid max-lg:min-h-11 max-lg:min-w-11 pointer-coarse:min-h-11 pointer-coarse:min-w-11">
              <Icons.X className="h-5 w-5 sm:h-4 sm:w-4" aria-hidden="true" />
              <span className="sr-only">{t("common:close")}</span>
            </SheetClose>
          </div>
        </SheetHeader>

        <div className="min-h-0 flex-1 space-y-6 overflow-y-auto px-6 py-5">
          {failedQueries.length > 0 && (
            <div
              role="alert"
              className="bg-muted/50 flex items-center justify-between gap-3 rounded-md p-4 text-sm"
            >
              {t("spending:payeeInsight.loadError")}
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                onClick={() => failedQueries.forEach((query) => void query.refetch())}
              >
                {t("common:retry")}
              </Button>
            </div>
          )}
          <section>
            <p className="text-muted-foreground text-xs">
              {formatCalendarDate(startKey, {
                month: "short",
                day: "numeric",
                ...(startKey.slice(0, 4) !== endKey.slice(0, 4) && { year: "numeric" }),
              })}
              {" – "}
              {formatCalendarDate(endKey, {
                month: "short",
                day: "numeric",
                year: "numeric",
              })}
            </p>
            <p className="text-3xl font-semibold tracking-tight tabular-nums">
              {currency ? (
                text.money(amount, currency)
              ) : failedQueries.length > 0 ? (
                "—"
              ) : (
                <Skeleton className="h-9 w-32" />
              )}
            </p>
            <p className="text-muted-foreground text-sm">
              {t("spending:payeeInsight.transactionsAverage", {
                count,
                average: money(count > 0 ? amount / count : 0),
              })}
            </p>
            {delta != null && delta !== 0 && (
              <p className="text-muted-foreground text-sm">
                {t(
                  delta > 0
                    ? "spending:payeeInsight.moreThanBefore"
                    : "spending:payeeInsight.lessThanBefore",
                  { pct: `${Math.round(Math.abs(delta))}%` },
                )}
              </p>
            )}
          </section>

          <section className="grid grid-cols-2 gap-2">
            <Figure
              label={t("spending:payeeInsight.lastYear")}
              value={yearFailed ? "—" : lastYear ? money(yearTotal) : undefined}
              detail={
                lastYear
                  ? t("spending:payeeInsight.perMonth", { amount: money(yearTotal / 12) })
                  : undefined
              }
            />
            <Figure
              label={t("spending:payeeInsight.allTime")}
              value={
                usageFailed
                  ? "—"
                  : allTime
                    ? usageMoney(spending ? allTime.spent : allTime.income)
                    : undefined
              }
              detail={
                allTime
                  ? t("spending:payees.transactionCount", { count: allTime.transactionCount })
                  : undefined
              }
            />
          </section>

          {months.length > 0 && (
            <section className="space-y-2">
              <h3 className="text-sm font-medium">{t("spending:payeeInsight.lastYear")}</h3>
              <div
                role="img"
                aria-label={t("spending:payeeInsight.monthsLabel", {
                  count: [...byMonth.values()].filter((value) => value > 0).length,
                })}
                className="flex h-16 items-end gap-1"
              >
                {months.map((month) => {
                  const value = byMonth.get(month) ?? 0;
                  return (
                    <span
                      key={month}
                      data-month={month}
                      title={value > 0 ? money(value) : undefined}
                      style={
                        value > 0 && largest > 0
                          ? { height: `${Math.max(8, (value / largest) * 100)}%` }
                          : undefined
                      }
                      className={
                        value > 0
                          ? "bg-chart-1 block flex-1 rounded-sm"
                          : "bg-muted block h-0.5 flex-1 rounded-sm"
                      }
                    />
                  );
                })}
              </div>
              <div aria-hidden="true" className="text-muted-foreground text-2xs flex gap-1">
                {months.map((month) => (
                  <span key={month} className="flex-1 text-center">
                    {formatCalendarDate(`${month}-01`, { month: "narrow" })}
                  </span>
                ))}
              </div>
            </section>
          )}

          {categories.length > 0 && (
            <section className="space-y-2">
              <h3 className="text-sm font-medium">{t("spending:payeeInsight.categories")}</h3>
              <ul className="space-y-2">
                {categories.map((category) => (
                  <li key={category.categoryId} className="space-y-1 text-sm">
                    <span className="flex items-center justify-between gap-3">
                      <CategoryIconTile icon={category.icon} color={category.color} />
                      <span className="min-w-0 flex-1 truncate">
                        {getCategoryLabel(
                          t,
                          category.taxonomyId,
                          category.categoryId,
                          category.name,
                        )}
                      </span>
                      <span className="shrink-0 tabular-nums">{money(category.spent)}</span>
                    </span>
                    <span className="bg-foreground/5 ms-9 block h-1.5 overflow-hidden rounded-full">
                      <span
                        className={cn(
                          "block h-full rounded-full",
                          !category.color && "bg-foreground/40",
                        )}
                        style={{
                          width: `${categoryTotal > 0 ? (category.spent / categoryTotal) * 100 : 0}%`,
                          backgroundColor: category.color ?? undefined,
                        }}
                      />
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          )}

          <section className="divide-border/60 divide-y border-y text-sm">
            <LinkRow
              label={t("spending:payees.transactions")}
              to={`/activities?${transactions.toString()}`}
              value={t("spending:payees.transactionCount", { count })}
              onFollow={onClose}
            />
          </section>
        </div>
      </SheetContent>
      {dialogs}
    </Sheet>
  );
}

function Figure({ label, value, detail }: { label: string; value?: string; detail?: string }) {
  return (
    <div className="bg-muted/50 rounded-md px-3 py-2">
      <p className="text-muted-foreground truncate text-xs">{label}</p>
      {value === undefined ? (
        <Skeleton className="my-1 h-5 w-20" />
      ) : (
        <p className="font-semibold tabular-nums">{value}</p>
      )}
      {detail && <p className="text-muted-foreground text-xs">{detail}</p>}
    </div>
  );
}

interface LinkRowProps {
  label: string;
  to: string;
  value: string;
  onFollow: () => void;
}

function LinkRow({ label, to, value, onFollow }: LinkRowProps) {
  return (
    <div className="flex items-center justify-between gap-3 py-3">
      <span className="text-muted-foreground">{label}</span>
      <Link
        to={to}
        onClick={onFollow}
        className="text-primary inline-flex items-center gap-1 font-medium underline-offset-4 hover:underline"
      >
        {value}
        <Icons.ChevronRight className="h-4 w-4 rtl:rotate-180" aria-hidden="true" />
      </Link>
    </div>
  );
}
