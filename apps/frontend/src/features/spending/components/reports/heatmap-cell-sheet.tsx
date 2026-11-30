import type { SpendingDateRange } from "../../lib/date-range-params";
import { activityTexts } from "@/lib/activity-utils";
import type { TFunction } from "i18next";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { useAccounts } from "@/hooks/use-accounts";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { Account } from "@/lib/types";
import { cn, formatDateISO, resolveDisplayTimezone } from "@/lib/utils";
import {
  Icons,
  PrivacyAmount,
  Sheet,
  SheetContent,
  SheetTitle,
  useAmountFormatting,
  useDateFormatting,
  useLocalizationSettings,
  useNumberFormatting,
  type FormattingApi,
  buttonVariants,
} from "@wealthfolio/ui";

import { createFormatter } from "@wealthfolio/ui/lib/formatting";
import { getVisibleSpendingAmount, isCashActivityOutflow } from "../../lib/constants";
import { createZonedDayHourFormatter } from "../../lib/timezone";
import { secondaryTexts } from "../../lib/transactions-helpers";
import type { CashActivity } from "../../types/cash-activity";

interface HeatmapCellSheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Pre-filtered activities for the selected weekday + hour bucket. */
  activities: CashActivity[];
  /** Localized weekday name (e.g. "Mon"). Null while closed. */
  dayLabel: string | null;
  /** Hour-of-day 0..23 of the bucket. Null while closed. */
  hour: number | null;
  /** Exclusive hour-of-day upper bound. Null while closed. */
  endHour: number | null;
  timezone?: string | null;
  currency: string;
  customRange?: SpendingDateRange;
  /** The payees `activities` is limited to. */
  payeeIds?: string[];
}

/**
 * Right-side drawer listing cash activities that fell in a single weekday-hour
 * bucket of the last-12-weeks heatmap. Activities are filtered upstream — this
 * component is purely presentational.
 */
export function HeatmapCellSheet({
  open,
  onOpenChange,
  activities,
  dayLabel,
  hour,
  endHour,
  timezone,
  currency,
  customRange,
  payeeIds,
}: HeatmapCellSheetProps) {
  const localizationSettings = useLocalizationSettings();
  const amountFormatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();

  const zonedFormatting = useMemo(
    () => createFormatter(localizationSettings.locale, resolveDisplayTimezone(timezone)),
    [localizationSettings.locale, timezone],
  );
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { accounts = [] } = useAccounts({ filterActive: false });
  const accountById = useMemo(() => {
    const m = new Map<string, Account>();
    accounts.forEach((a) => m.set(a.id, a));
    return m;
  }, [accounts]);

  // Header stats: total, count, average, largest single outflow.
  const stats = useMemo(() => {
    let total = 0;
    let largest = 0;
    const outflowAmounts: number[] = [];
    for (const it of activities) {
      const account = accountById.get(it.accountId);
      // Same figure the heatmap cell was built from, so the two agree.
      const amt = getVisibleSpendingAmount(it, account?.accountType);
      if (amt <= 0) continue;
      total += amt;
      if (amt > largest) largest = amt;
      outflowAmounts.push(amt);
    }
    const count = outflowAmounts.length;
    const avg = count > 0 ? total / count : 0;
    // Median used to flag outliers in the list — avoids the mean being dragged
    // by a single huge purchase (e.g. a $3,550 vacation) in a 12-row set.
    const sorted = outflowAmounts.slice().sort((a, b) => a - b);
    const mid = Math.floor(sorted.length / 2);
    const median =
      sorted.length === 0
        ? 0
        : sorted.length % 2 === 0
          ? (sorted[mid - 1] + sorted[mid]) / 2
          : sorted[mid];
    return { total, count, avg, largest, median };
  }, [activities, accountById]);

  // Group by ISO week (Mon-start) so the dense list breaks into legible chunks.
  const grouped = useMemo(
    () => groupByWeek(activities, accountById, timezone, t, dateFormatting),
    [activities, accountById, timezone, t, dateFormatting],
  );

  const hourLabel = hour == null ? "" : formatHourRange(hour, endHour, dateFormatting);

  // The transactions page filters can't pin to a specific weekday+hour, but we
  // can deep-link to the same 12-week window so the user keeps context.
  const transactionsLink = useMemo(() => {
    const end = new Date();
    const start = new Date(end);
    start.setDate(end.getDate() - 12 * 7);
    const params = new URLSearchParams();
    params.set("tab", "spending");
    params.set("from", formatDateISO(customRange?.from ?? start));
    params.set("to", formatDateISO(customRange?.to ?? end));
    if (payeeIds) params.set("payees", payeeIds.join(","));
    return `/activities?${params.toString()}`;
  }, [customRange, payeeIds]);

  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent className="flex w-full flex-col gap-0 p-0 sm:max-w-lg">
        {/* ── Header ─────────────────────────────────────────────────── */}
        <header
          className="border-border/60 relative border-b px-6 pb-5"
          style={{
            paddingTop: "1.5rem",
            backgroundImage:
              "linear-gradient(to bottom, color-mix(in oklch, var(--heatmap-accent) 25%, transparent) 0%, color-mix(in oklch, var(--heatmap-accent) 10%, transparent) 55%, transparent 100%)",
          }}
        >
          <div
            className="text-2xs font-semibold tracking-[0.14em] uppercase"
            style={{ color: "var(--heatmap-accent)" }}
          >
            {t("spending:heatmapSheet.eyebrow")}
          </div>
          <div className="mt-2 flex items-start gap-3">
            <span
              className="mt-0.5 flex h-10 w-10 shrink-0 items-center justify-center rounded-lg"
              style={{
                backgroundColor: "color-mix(in oklch, var(--heatmap-accent) 12%, transparent)",
                color: "var(--heatmap-accent)",
              }}
            >
              <Icons.Calendar className="h-5 w-5" />
            </span>
            <div className="min-w-0 flex-1">
              <SheetTitle className="text-foreground text-lg font-semibold tracking-tight">
                {dayLabel ? `${dayLabel} · ${hourLabel}` : t("spending:heatmapSheet.activity")}
              </SheetTitle>
              <p className="text-muted-foreground mt-0.5 text-xs">
                {t(
                  customRange
                    ? "spending:heatmapSheet.customSubtitle"
                    : "spending:heatmapSheet.subtitle",
                )}
              </p>
            </div>
          </div>

          <div className="mt-5 grid grid-cols-4 gap-3">
            <Stat
              label={t("spending:heatmapSheet.total")}
              value={
                isBalanceHidden
                  ? "••••"
                  : amountFormatting.formatCompactAmount(stats.total, currency)
              }
              hint={null}
            />
            <Stat
              label={t("spending:heatmapSheet.tx")}
              value={numberFormatting.formatDecimal(stats.count)}
              hint={stats.count === 0 ? t("spending:heatmapSheet.none") : null}
            />
            <Stat
              label={t("spending:heatmapSheet.avgPerTx")}
              value={
                isBalanceHidden ? "••••" : amountFormatting.formatCompactAmount(stats.avg, currency)
              }
              hint={null}
            />
            <Stat
              label={t("spending:heatmapSheet.largest")}
              value={
                isBalanceHidden
                  ? "••••"
                  : amountFormatting.formatCompactAmount(stats.largest, currency)
              }
              hint={null}
            />
          </div>
        </header>

        {/* ── Body ───────────────────────────────────────────────────── */}
        <div className="flex-1 overflow-y-auto px-6 py-5">
          {activities.length === 0 ? (
            <div className="text-muted-foreground border-border/60 flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed py-12 text-center text-sm">
              <Icons.Activity className="h-6 w-6 opacity-50" aria-hidden />
              <div>{t("spending:heatmapSheet.noSpending")}</div>
            </div>
          ) : (
            <div className="space-y-6">
              {grouped.map((group) => (
                <section key={group.key}>
                  <header className="mb-2 flex items-baseline justify-between">
                    <h3 className="text-foreground text-xs font-semibold tracking-wide uppercase">
                      {group.label}
                    </h3>
                    <span className="text-muted-foreground/80 text-2xs tabular-nums">
                      {group.items.length} ·{" "}
                      {isBalanceHidden
                        ? "••••"
                        : amountFormatting.formatCompactAmount(group.total, currency)}
                    </span>
                  </header>
                  <ul className="divide-border/40 divide-y">
                    {group.items.map((it) => {
                      const account = accountById.get(it.accountId);
                      const amt = parseFloat(it.amount ?? "0");
                      const safeAmt = Number.isFinite(amt) ? amt : 0;
                      const isOutflow = isCashActivityOutflow(
                        it.activityType,
                        account?.accountType,
                      );
                      const isOutlier =
                        isOutflow && stats.median > 0 && safeAmt >= stats.median * 3;
                      const texts = activityTexts(it.description, it.notes);
                      const secondary = secondaryTexts(it, it.payee);
                      return (
                        <li
                          key={it.id}
                          className="hover:bg-muted/30 flex items-center gap-2.5 px-1 py-2 transition-colors"
                        >
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <span className="text-foreground truncate text-sm leading-tight font-medium">
                                {it.payee?.name || texts.description || texts.note || (
                                  <span className="text-muted-foreground italic">
                                    {it.activityType.toLowerCase()}
                                  </span>
                                )}
                              </span>
                              {isOutlier && (
                                <span className="text-2xs bg-warning-subtle text-warning-subtle-foreground rounded-full px-1.5 py-px font-semibold tracking-wide uppercase">
                                  {t("spending:heatmapSheet.outlier")}
                                </span>
                              )}
                            </div>
                            {secondary ? (
                              <div
                                dir="auto"
                                className="text-muted-foreground text-2xs mt-0.5 truncate"
                              >
                                {secondary}
                              </div>
                            ) : null}
                            <div className="text-muted-foreground/80 text-2xs mt-0.5 flex items-center gap-1 leading-tight">
                              <span className="tabular-nums">
                                {formatZonedTime(it.activityDate, zonedFormatting)}
                              </span>
                              <span aria-hidden>·</span>
                              <span>{formatZonedDate(it.activityDate, zonedFormatting)}</span>
                              <span aria-hidden>·</span>
                              <span className="truncate">{account?.name ?? it.accountId}</span>
                            </div>
                          </div>
                          <div
                            className={cn(
                              "shrink-0 text-end text-sm font-semibold tabular-nums leading-tight",
                              isOutflow ? "text-foreground" : "text-success",
                            )}
                          >
                            {isOutflow ? "−" : "+"}
                            <PrivacyAmount value={safeAmt} currency={it.currency} />
                            {it.currency !== currency && (
                              <span className="text-muted-foreground/70 text-2xs ms-1 tracking-wide uppercase">
                                {it.currency}
                              </span>
                            )}
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ))}
            </div>
          )}
        </div>

        {/* ── Footer ─────────────────────────────────────────────────── */}
        <div className="border-border/60 bg-background/70 border-t px-6 py-3 backdrop-blur">
          <Link
            to={transactionsLink}
            onClick={() => onOpenChange(false)}
            className={cn(buttonVariants({ size: "sm" }), "w-full")}
          >
            {t("spending:categorySheet.openInTransactions")}
            <Icons.ArrowRight className="ms-1.5 h-3.5 w-3.5 rtl:rotate-180" aria-hidden />
          </Link>
        </div>
      </SheetContent>
    </Sheet>
  );
}

function Stat({
  label,
  value,
  hint,
}: {
  label: string;
  value: React.ReactNode;
  hint: string | null;
}) {
  return (
    <div>
      <div className="text-muted-foreground/70 text-2xs font-semibold tracking-[0.12em] uppercase">
        {label}
      </div>
      <div className="text-foreground mt-1 text-base font-semibold tracking-tight tabular-nums">
        {value}
      </div>
      {hint && <div className="text-muted-foreground/70 text-2xs mt-0.5 truncate">{hint}</div>}
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────

interface WeekGroup {
  key: string;
  label: string;
  items: CashActivity[];
  total: number;
}

/** Bucket activities into Monday-anchored ISO weeks, newest first. */
function groupByWeek(
  activities: CashActivity[],
  accountById: Map<string, Account>,
  timezone: string | null | undefined,
  t: TFunction,
  formatting: Pick<FormattingApi, "formatCalendarDate">,
): WeekGroup[] {
  const byKey = new Map<string, { label: string; items: CashActivity[] }>();
  const getZonedDayHour = createZonedDayHourFormatter(timezone);
  for (const it of activities) {
    const d = new Date(it.activityDate);
    if (isNaN(d.getTime())) continue;
    const zoned = getZonedDayHour(d);
    if (!zoned) continue;
    const key = mondayKeyForDayKey(zoned.dayKey);
    const entry = byKey.get(key) ?? {
      label: t("spending:heatmapSheet.weekOf", {
        date: formatDateKeyLabel(key, formatting),
      }),
      items: [],
    };
    entry.items.push(it);
    byKey.set(key, entry);
  }
  const groups: WeekGroup[] = [];
  for (const [key, entry] of byKey) {
    entry.items.sort((a, b) => b.activityDate.localeCompare(a.activityDate));
    // Match the header's positive, included spending total; rows retain their full amounts.
    const total = entry.items.reduce(
      (sum, activity) =>
        sum +
        Math.max(
          0,
          getVisibleSpendingAmount(activity, accountById.get(activity.accountId)?.accountType),
        ),
      0,
    );
    groups.push({
      key,
      label: entry.label,
      items: entry.items,
      total,
    });
  }
  groups.sort((a, b) => b.key.localeCompare(a.key));
  return groups;
}

function mondayKeyForDayKey(dayKey: string): string {
  const [year, month, day] = dayKey.split("-").map(Number);
  const date = new Date(Date.UTC(year, month - 1, day));
  const weekday = (date.getUTCDay() + 6) % 7; // Mon=0..Sun=6
  date.setUTCDate(date.getUTCDate() - weekday);
  return formatUtcDateKey(date);
}

function formatUtcDateKey(date: Date): string {
  return `${date.getUTCFullYear()}-${String(date.getUTCMonth() + 1).padStart(2, "0")}-${String(
    date.getUTCDate(),
  ).padStart(2, "0")}`;
}

function formatDateKeyLabel(
  dayKey: string,
  formatting: Pick<FormattingApi, "formatCalendarDate">,
): string {
  const [year, month, day] = dayKey.split("-").map(Number);
  return formatting.formatCalendarDate(
    { year, month, day },
    {
      month: "short",
      day: "numeric",
      year: "numeric",
    },
  );
}

function formatZonedTime(value: string, formatting: Pick<FormattingApi, "formatTime">): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "-";
  return formatting.formatTime(date, {
    hour: "numeric",
    minute: "2-digit",
  });
}

function formatZonedDate(value: string, formatting: Pick<FormattingApi, "formatDate">): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "-";
  return formatting.formatDate(date, {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

function formatHourRange(
  hour: number,
  endHour: number | null,
  formatting: Pick<FormattingApi, "formatTimeOfDay">,
): string {
  const start = formatHour(hour, formatting);
  const end = formatHour(endHour ?? hour + 1, formatting);
  return `${start} – ${end}`;
}

function formatHour(h: number, formatting: Pick<FormattingApi, "formatTimeOfDay">): string {
  return formatting.formatTimeOfDay(
    { hour: h % 24, minute: 0 },
    {
      hour: "numeric",
    },
  );
}
