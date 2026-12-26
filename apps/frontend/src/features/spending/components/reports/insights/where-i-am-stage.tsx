import type { TFunction } from "i18next";
import { useMemo, useState, type FC, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import type { TaxonomyCategory } from "@/lib/types";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { cn } from "@/lib/utils";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Icons,
  PrivacyAmount,
  Skeleton,
  useAmountFormatting,
  useDateFormatting,
  useNumberFormatting,
  type FormattingApi,
  useIsMobile,
  useLocalizationSettings,
} from "@wealthfolio/ui";

import { useSavingsInCashFlow } from "../../../hooks/use-savings-in-cash-flow";
import { useSpendingSettings } from "../../../hooks/use-spending-settings";
import { ancestorChain, rollUpToTopLevel, topCategoryId } from "../../../lib/category-rollup";
import { getZonedDateParts } from "../../../lib/timezone";
import type { ReportsRange } from "../../../lib/reports-period";
import type { BudgetCategoryRow, BudgetSnapshot } from "../../../types/budget";
import type { PaceState } from "../../../types/insight";
import type { CategoryBreakdownRow, MonthBucket, MonthlyReport } from "../../../types/report";
import { CategoryHierarchyTable, type CategorySort } from "../category-hierarchy-table";
import {
  formatMonthDay,
  formatMonthName,
  formatPercentValue,
  formatShortMonthName,
} from "./format";
import { MoneyFlowSection } from "./money-flow-section";
import { badgeVariants } from "@wealthfolio/ui";
import { Card } from "@wealthfolio/ui/components/ui/card";

// ─── shared chrome ────────────────────────────────────────────────────────

// Padding and the soft diagonal sheen these cards keep over the theme's card surface.
const CARD_CLASS =
  "bg-linear-to-br from-white/[0.07] via-transparent to-black/[0.04] p-5 dark:from-white/[0.025] dark:to-black/[0.06]";
const LABEL_CLASS = "text-muted-foreground/70 text-2xs font-semibold uppercase tracking-[0.12em]";
const SPENDING_TAXONOMY = "spending_categories";

// ═════════════════════════════════════════════════════════════════════════
// Top of page — pace narrative + spent + cashflow
// ═════════════════════════════════════════════════════════════════════════

export interface WhereIAmStageProps {
  range: ReportsRange;
  priorRange?: ReportsRange;
  currentReport: MonthlyReport | undefined;
  priorReport: MonthlyReport | undefined;
  months: MonthBucket[];
  taxonomyCategories: TaxonomyCategory[];
  incomeCategories: TaxonomyCategory[];
  savingsCategories: TaxonomyCategory[];
  budget: BudgetSnapshot | undefined;
  currency: string;
  isLoading: boolean;
  /**
   * Reconciled pace shipped by the backend. When provided, the pace card uses
   * it verbatim instead of re-deriving daysElapsed/dailyAvg/projection locally
   * — this is the same payload that drives headline.spent so the surfaces
   * agree by construction. Falls back to the local derivation when absent.
   */
  reconciledPace?: PaceState;
  /** Reserved for callers that want to scroll to the breakdown — currently unused. */
  onJumpToBreakdown?: () => void;
  onCategoryClick?: (categoryId: string) => void;
}

export function WhereIAmStage({
  range,
  priorRange,
  currentReport,
  priorReport,
  months,
  taxonomyCategories,
  incomeCategories,
  savingsCategories,
  budget,
  currency,
  isLoading,
  reconciledPace,
  onCategoryClick,
}: WhereIAmStageProps) {
  const dateFormatting = useDateFormatting();
  const isMobile = useIsMobile();
  // One switch (on the money flow) for the chart and the net cashflow card.
  const [includeSavings, setIncludeSavings] = useSavingsInCashFlow();
  const periodLabel = useMemo(
    () => buildPeriodSubtitle(range, dateFormatting),
    [range, dateFormatting],
  );

  return (
    <div className="flex flex-col gap-6">
      <div className="grid gap-4 md:grid-cols-3">
        <PaceCard
          range={range}
          spent={currentReport?.current.outflow ?? 0}
          budget={budget}
          currency={currency}
          isLoading={isLoading}
          reconciledPace={reconciledPace}
        />
        <SpentThisPeriodCard
          range={range}
          priorRange={priorRange}
          spent={currentReport?.current.outflow ?? 0}
          priorSpent={priorReport?.current.outflow}
          breakdown={currentReport?.spendingBreakdown ?? []}
          taxonomyCategories={taxonomyCategories}
          currency={currency}
          isLoading={isLoading}
        />
        <NetCashflowCard
          months={months}
          currency={currency}
          isLoading={isLoading}
          includeSavings={includeSavings}
        />
      </div>
      <MoneyFlowSection
        // A new date range starts the flow fresh (no zoom carried over).
        key={`${range.start.getTime()}:${range.end.getTime()}`}
        periodLabel={periodLabel}
        currentReport={currentReport}
        budget={budget}
        spendingCategories={taxonomyCategories}
        incomeCategories={incomeCategories}
        savingsCategories={savingsCategories}
        currency={currency}
        isLoading={isLoading}
        isMobile={!!isMobile}
        includeSavings={includeSavings}
        onIncludeSavingsChange={setIncludeSavings}
        onCategoryClick={onCategoryClick}
      />
      <BreakdownCanvas
        currentReport={currentReport}
        priorReport={priorReport}
        budget={budget}
        taxonomyCategories={taxonomyCategories}
        currency={currency}
        range={range}
        isLoading={isLoading}
        onCategoryClick={onCategoryClick}
      />
    </div>
  );
}

// ═════════════════════════════════════════════════════════════════════════
// Pace card — narrative-style hero
// ═════════════════════════════════════════════════════════════════════════

interface PaceCardProps {
  range: ReportsRange;
  spent: number;
  budget: BudgetSnapshot | undefined;
  currency: string;
  isLoading: boolean;
  /**
   * Reconciled pace from the backend insight payload. When provided, drives
   * daysElapsed/dailyAvg/projectedSpend directly so this card agrees with
   * headline.spent. Falls back to the local derivation when absent.
   */
  reconciledPace?: PaceState;
}

const PaceCard: FC<PaceCardProps> = ({
  range,
  spent,
  budget,
  currency,
  isLoading,
  reconciledPace,
}) => {
  const localizationSettings = useLocalizationSettings();
  const amountFormatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();
  const formatting = useMemo<FormattingApi>(
    () => ({
      ...localizationSettings,
      ...amountFormatting,
      ...numberFormatting,
      ...dateFormatting,
    }),
    [localizationSettings, amountFormatting, numberFormatting, dateFormatting],
  );

  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  // `spendingPlanned` is the period-level target straight from the insight
  // payload (already buffered + prorated). No range.months multiplier.
  const target = budget?.computed.totals.spendingPlanned ?? 0;

  const pace = useMemo(
    () =>
      computePace(range, spent, target, currency, isBalanceHidden, t, formatting, reconciledPace),
    [range, spent, target, currency, isBalanceHidden, t, formatting, reconciledPace],
  );

  if (isLoading) {
    return (
      <Card className={CARD_CLASS}>
        <Skeleton className="h-2 w-full" />
        <Skeleton className="mt-4 h-3 w-32" />
        <Skeleton className="mt-3 h-20 w-full" />
        <Skeleton className="mt-6 h-2 w-full" />
        <Skeleton className="mt-2 h-3 w-2/3" />
      </Card>
    );
  }

  const status = pace.status;
  const statusColor =
    status === "over"
      ? "var(--destructive)"
      : status === "approach"
        ? "var(--status-warn)"
        : "var(--success)";
  const statusLabel =
    status === "over"
      ? t("spending:whereIAm.statusOverBudget")
      : status === "approach"
        ? t("spending:whereIAm.statusTrendingHigh")
        : t("spending:whereIAm.statusOnTrack");

  if (target <= 0) {
    return (
      <Card className={CARD_CLASS}>
        <div className={LABEL_CLASS}>{t("spending:whereIAm.noBudgetSet")}</div>
        <p className="text-foreground mt-3 text-lg leading-snug font-semibold tracking-tight">
          {t("spending:whereIAm.noBudgetTitle")}
        </p>
        <p className="text-muted-foreground/80 mt-2 text-sm">
          {t("spending:whereIAm.noBudgetBody")}
        </p>
        <Link
          to="/spending/budget"
          className="text-foreground mt-6 inline-flex items-center gap-1 text-xs font-medium underline-offset-4 hover:underline"
        >
          {t("spending:whereIAm.createBudget")}
        </Link>
      </Card>
    );
  }

  return (
    <Card className={CARD_CLASS}>
      {/* Row 1 — label + context (matches the other two cards' top row) */}
      <div className="flex items-baseline justify-between gap-2">
        <div className="inline-flex items-center gap-1.5">
          <span
            className="block h-1.5 w-1.5 rounded-full"
            style={{ backgroundColor: statusColor }}
          />
          <span className={LABEL_CLASS} style={{ color: statusColor }}>
            {statusLabel}
          </span>
        </div>
        <span className="text-muted-foreground/70 text-2xs">{pace.contextRight}</span>
      </div>

      {/* Row 2 — text insight (replaces the redundant "big number" — that fact
          already lives in the Spent card next to it). Serif for editorial feel. */}
      <div className="mt-3">{pace.narrative}</div>

      {/* Row 3 — progress bar with pace tick */}
      <div className="bg-foreground/10 relative mt-4 h-2 w-full overflow-hidden rounded-full">
        <div
          className="h-full rounded-full transition-all"
          style={{
            width: `${Math.min(100, pace.percentSpent * 100)}%`,
            backgroundColor: statusColor,
            opacity: 0.7,
          }}
        />
        <div
          className="bg-foreground/70 absolute inset-y-0 w-px"
          style={{ insetInlineStart: `${Math.min(100, pace.percentPace * 100)}%` }}
          aria-hidden
          title={t("spending:whereIAm.paceTitle", {
            pct: formatPercentValue(pace.percentPace * 100, numberFormatting, { digits: 0 }),
          })}
        />
      </div>
    </Card>
  );
};

interface PaceComputed {
  status: "ok" | "approach" | "over";
  narrative: ReactNode;
  contextRight: string;
  percentSpent: number;
  percentPace: number;
  dailyAvg: number;
  expectedDailyPace: number;
  projection: number;
  /** Spent − expectedSoFar. Positive = over pace, negative = under. */
  diffFromPace: number;
}

function computePace(
  range: ReportsRange,
  spent: number,
  target: number,
  currency: string,
  isBalanceHidden: boolean,
  t: TFunction,
  formatting: FormattingApi,
  reconciledPace?: PaceState,
): PaceComputed {
  // Determine elapsed fraction of the active range. For periods that include
  // "today" we treat (today - start)/(end - start) as elapsed; for fully-past
  // ranges elapsed = 1 (everything has happened).
  const now = Date.now();
  const startMs = range.start.getTime();
  const endMs = range.end.getTime();
  const isLive = now >= startMs && now <= endMs;
  const elapsed = isLive ? Math.max(0.001, (now - startMs) / (endMs - startMs)) : 1;

  const totalDays = range.days;
  // Prefer reconciled values from the backend insight payload so this card
  // agrees with headline.spent / status / pace by construction. Fall back to
  // a local derivation only when the caller didn't pass a reconciled pace
  // (e.g. older callers still being wired up).
  const daysElapsed = reconciledPace
    ? Math.max(0, reconciledPace.daysElapsed)
    : isLive
      ? Math.max(1, Math.round(totalDays * elapsed))
      : totalDays;
  const daysRemaining = reconciledPace
    ? Math.max(0, reconciledPace.daysRemaining)
    : Math.max(0, totalDays - daysElapsed);

  // Day-1 / very-early-period guard: a single charge on day 1 would project
  // to spent × totalDays, producing absurd "projected $20k" headlines.
  // Suppress projection until we have at least 7 days of data, matching the
  // forecast-reliability rule already used by budget-line-chart-card.tsx.
  const PROJECTION_MIN_DAYS = 7;
  const projectionReliable = !isLive || daysElapsed >= PROJECTION_MIN_DAYS;

  const dailyAvg = reconciledPace?.dailyAvg ?? (daysElapsed > 0 ? spent / daysElapsed : 0);
  const expectedDailyPace = target > 0 && totalDays > 0 ? target / totalDays : 0;

  const percentSpent = target > 0 ? spent / target : 0;
  const percentPace = isLive ? elapsed : 1;

  const projection = !isLive
    ? spent
    : !projectionReliable
      ? spent
      : (reconciledPace?.projectedSpend ?? dailyAvg * totalDays);
  const expectedSoFar = reconciledPace?.expectedSpendToDate ?? expectedDailyPace * daysElapsed;
  const diffFromPace = spent - expectedSoFar;

  const status: PaceComputed["status"] =
    percentSpent > 1 ? "over" : percentSpent >= 0.85 ? "approach" : "ok";

  // Right-side context line. "left in [month]" only makes sense when the
  // window IS that month; for multi-month windows say "left in the period".
  const contextRight = !isLive
    ? t("spending:whereIAm.periodClosed", { count: totalDays })
    : daysRemaining === 0
      ? t("spending:whereIAm.lastDay")
      : t("spending:whereIAm.daysLeftIn", {
          days: t("spending:whereIAm.daysCount", { count: daysRemaining }),
          scope:
            range.months <= 1
              ? t("spending:whereIAm.inMonth", { month: formatMonthName(range.end, formatting) })
              : t("spending:whereIAm.inPeriod"),
        });

  // Narrative sentence. When the window is closed OR today is the last day,
  // there's nothing to project — describe the actual outcome instead.
  const isComplete = !isLive || daysRemaining === 0;
  const closeLabel =
    range.months <= 1 ? t("spending:whereIAm.monthEnd") : t("spending:whereIAm.periodClose");
  const narrative = isComplete
    ? buildClosedNarrative({
        spent,
        target,
        currency,
        isBalanceHidden,
        t,
        formatting,
      })
    : buildLiveNarrative({
        diffFromPace,
        projection,
        target,
        currency,
        closeLabel,
        isBalanceHidden,
        t,
        formatting,
      });

  return {
    status,
    narrative,
    contextRight,
    percentSpent,
    percentPace,
    dailyAvg,
    expectedDailyPace,
    projection,
    diffFromPace,
  };
}

function buildLiveNarrative({
  diffFromPace,
  projection,
  target,
  currency,
  closeLabel,
  isBalanceHidden,
  t,
  formatting,
}: {
  diffFromPace: number;
  projection: number;
  target: number;
  currency: string;
  closeLabel: string;
  isBalanceHidden: boolean;
  t: TFunction;
  formatting: FormattingApi;
}): ReactNode {
  const direction =
    diffFromPace > 0 ? t("spending:whereIAm.overPace") : t("spending:whereIAm.underPace");
  const colorClass = diffFromPace > 0 ? "text-destructive" : "text-success";
  const projColorClass = projection > target ? "text-destructive" : "text-success";
  const pctOfBudget = target > 0 ? (projection / target) * 100 : 0;

  return (
    <div className="flex flex-col gap-1.5">
      <div
        className={cn("text-lg font-medium leading-tight tracking-tight md:text-xl", colorClass)}
      >
        <span className="tabular-nums">
          {isBalanceHidden
            ? "••••"
            : formatting.formatCompactAmount(Math.abs(diffFromPace), currency)}
        </span>{" "}
        <span className="font-serif">{direction}</span>
      </div>
      <div className="text-foreground/90 text-sm">
        {t("spending:whereIAm.projectedPrefix")}{" "}
        <span className={cn("font-medium tabular-nums", projColorClass)}>
          {isBalanceHidden ? "••••" : formatting.formatCompactAmount(projection, currency)}
        </span>{" "}
        {t("spending:whereIAm.byClose", { close: closeLabel })}
      </div>
      <div className="text-muted-foreground/80 text-xs tabular-nums">
        {t("spending:whereIAm.ofBudget", {
          pct: formatPercentValue(pctOfBudget, formatting, { digits: 0 }),
        })}
      </div>
    </div>
  );
}

function buildClosedNarrative({
  spent,
  target,
  currency,
  isBalanceHidden,
  t,
  formatting,
}: {
  spent: number;
  target: number;
  currency: string;
  isBalanceHidden: boolean;
  t: TFunction;
  formatting: FormattingApi;
}): ReactNode {
  const diff = spent - target;
  const colorClass = diff > 0 ? "text-destructive" : "text-success";
  const pctOfBudget = target > 0 ? (spent / target) * 100 : 0;
  return (
    <div className="flex flex-col gap-1.5">
      <div
        className={cn("text-xl font-semibold tabular-nums tracking-tight md:text-2xl", colorClass)}
      >
        {t("spending:whereIAm.amountSpent", {
          amount: isBalanceHidden ? "••••" : formatting.formatCompactAmount(spent, currency),
        })}
      </div>
      <div className="text-foreground/90 text-sm">
        {t("spending:whereIAm.againstTarget", {
          target: isBalanceHidden ? "••••" : formatting.formatCompactAmount(target, currency),
        })}{" "}
        <span className={cn("font-medium", colorClass)}>
          {diff > 0 ? t("spending:whereIAm.overBy") : t("spending:whereIAm.underBy")}{" "}
          {isBalanceHidden ? "••••" : formatting.formatCompactAmount(Math.abs(diff), currency)}
        </span>
      </div>
      <div className="text-muted-foreground/80 text-xs tabular-nums">
        {t("spending:whereIAm.ofBudget", {
          pct: formatPercentValue(pctOfBudget, formatting, { digits: 0 }),
        })}
      </div>
    </div>
  );
}

// ═════════════════════════════════════════════════════════════════════════
// Spent this period card — segmented stacked bar + legend
// ═════════════════════════════════════════════════════════════════════════

interface SpentThisPeriodCardProps {
  range: ReportsRange;
  priorRange?: ReportsRange;
  spent: number;
  priorSpent?: number;
  breakdown: CategoryBreakdownRow[];
  taxonomyCategories: TaxonomyCategory[];
  currency: string;
  isLoading: boolean;
}

const SpentThisPeriodCard: FC<SpentThisPeriodCardProps> = ({
  range,
  priorRange,
  spent,
  priorSpent,
  breakdown,
  taxonomyCategories,
  currency,
  isLoading,
}) => {
  const numberFormatting = useNumberFormatting();
  const formatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { timezone } = useLocalizationSettings();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const segments = useMemo(
    () => buildShareSegments(breakdown, taxonomyCategories, spent, t),
    [breakdown, taxonomyCategories, spent, t],
  );

  const periodLabel = priorRange
    ? t("spending:whereIAm.spentThisPeriod")
    : range.months <= 1
      ? t("spending:whereIAm.spentThisMonth")
      : range.months <= 3
        ? t("spending:whereIAm.spentThisPeriod")
        : t("spending:whereIAm.spentMonths", { months: range.months });

  const deltaPct =
    priorSpent != null && priorSpent > 0 ? ((spent - priorSpent) / priorSpent) * 100 : null;

  const priorLabel = useMemo(() => {
    if (priorRange) {
      const format = (date: Date) =>
        dateFormatting.formatCalendarDate(getZonedDateParts(date, timezone), {
          month: "short",
          day: "numeric",
          year: "numeric",
        });
      return t("spending:whereIAm.vsRange", {
        from: format(priorRange.start),
        to: format(priorRange.end),
      });
    }
    if (range.months <= 1) {
      const prev = new Date(range.start);
      prev.setMonth(prev.getMonth() - 1);
      return t("spending:whereIAm.vsMonth", {
        month: formatShortMonthName(prev, dateFormatting),
      });
    }
    return t("spending:whereIAm.vsPrior");
  }, [dateFormatting, range, priorRange, timezone, t]);

  if (isLoading) {
    return (
      <Card className={CARD_CLASS}>
        <Skeleton className="h-3 w-24" />
        <Skeleton className="mt-3 h-7 w-32" />
        <Skeleton className="mt-4 h-1.5 w-full rounded-full" />
        <Skeleton className="mt-3 h-3 w-3/4" />
      </Card>
    );
  }

  return (
    <Card className={CARD_CLASS}>
      <div className={LABEL_CLASS}>{periodLabel}</div>
      <div className="mt-2 flex flex-wrap items-baseline justify-between gap-2">
        <div className="text-foreground text-lg font-semibold tracking-tight tabular-nums md:text-xl">
          <PrivacyAmount value={spent} currency={currency} />
        </div>
        {deltaPct != null && (
          <span
            className={cn(
              badgeVariants({
                variant:
                  Math.abs(deltaPct) < 1
                    ? "secondary"
                    : deltaPct > 0
                      ? "warning-subtle"
                      : "success-subtle",
              }),
              "text-2xs tabular-nums",
              Math.abs(deltaPct) < 1 && "bg-muted/50 text-muted-foreground",
            )}
          >
            {formatPercentValue(deltaPct, numberFormatting, { digits: 0, signDisplay: "always" })}{" "}
            {priorLabel}
          </span>
        )}
      </div>

      {/* Segmented stacked bar */}
      {segments.length > 0 ? (
        <>
          <div className="bg-foreground/5 mt-4 flex h-2 w-full overflow-hidden rounded-full">
            {segments.map((s, i) => (
              <div
                key={s.id}
                className="h-full"
                style={{
                  width: `${s.share}%`,
                  backgroundColor: s.color,
                  borderRight: i < segments.length - 1 ? "1px solid var(--card)" : undefined,
                }}
                title={`${s.name} · ${
                  isBalanceHidden ? "••••" : formatting.formatAmount(s.amount, currency)
                } (${formatPercentValue(s.share, numberFormatting, { digits: 1 })})`}
              />
            ))}
          </div>
          <div className="text-2xs mt-3 flex flex-wrap gap-x-3 gap-y-1">
            {segments.slice(0, 4).map((s) => (
              <span key={s.id} className="inline-flex items-center gap-1.5">
                <span
                  className="block h-1.5 w-1.5 rounded-full"
                  style={{ backgroundColor: s.color }}
                />
                <span className="text-foreground/80">{s.name}</span>
                <span className="text-muted-foreground/70 tabular-nums">
                  {formatPercentValue(s.share, numberFormatting, { digits: 0 })}
                </span>
              </span>
            ))}
            {segments.length > 4 && (
              <span className="text-muted-foreground/70 text-2xs inline-flex items-center">
                {t("spending:whereIAm.moreCount", { count: segments.length - 4 })}
              </span>
            )}
          </div>
        </>
      ) : (
        <div className="text-muted-foreground/70 mt-4 text-xs">
          {t("spending:hierarchy.noCategorizedSpending")}
        </div>
      )}
    </Card>
  );
};

interface ShareSegment {
  id: string;
  name: string;
  color: string;
  amount: number;
  share: number;
}

function buildShareSegments(
  breakdown: CategoryBreakdownRow[],
  taxonomyCategories: TaxonomyCategory[],
  total: number,
  t: TFunction,
): ShareSegment[] {
  if (total <= 0) return [];
  const meta = new Map(taxonomyCategories.map((c) => [c.id, c]));
  const byTop = new Map<string, { name: string; color: string | null; amount: number }>();
  for (const r of breakdown) {
    const topId = topCategoryId(r.categoryId, meta);
    const top = meta.get(topId);
    if (!top) continue;
    const e = byTop.get(topId) ?? { name: top.name, color: top.color ?? null, amount: 0 };
    e.amount += r.amount;
    byTop.set(topId, e);
  }
  const positiveEntries = Array.from(byTop.entries()).filter(([, e]) => e.amount > 0);
  const positiveTotal = positiveEntries.reduce((sum, [, e]) => sum + e.amount, 0);
  if (positiveTotal <= 0) return [];

  const sorted = positiveEntries
    .map(([id, e]) => ({
      id,
      name: getCategoryLabel(t, SPENDING_TAXONOMY, id, e.name),
      color: e.color ?? "#9CA3AF",
      amount: e.amount,
      share: (e.amount / positiveTotal) * 100,
    }))
    .sort((a, b) => b.amount - a.amount);
  const top = sorted.slice(0, 6);
  const rest = sorted.slice(6).reduce((s, x) => s + x.amount, 0);
  if (rest > 0) {
    top.push({
      id: "__other__",
      name: t("spending:hero.other"),
      color: "#9CA3AF",
      amount: rest,
      share: (rest / positiveTotal) * 100,
    });
  }
  return top;
}

// ═════════════════════════════════════════════════════════════════════════
// Net cashflow card
// ═════════════════════════════════════════════════════════════════════════

interface NetCashflowCardProps {
  months: MonthBucket[];
  currency: string;
  isLoading: boolean;
  /**
   * Whether net cashflow is what is left after saving too. When false it is
   * income less spending, and Net saved is a figure beside it, not part of it.
   */
  includeSavings: boolean;
}

const NetCashflowCard: FC<NetCashflowCardProps> = ({
  months,
  currency,
  isLoading,
  includeSavings,
}) => {
  const formatting = useNumberFormatting();
  const { t } = useTranslation();
  const totals = useMemo(() => {
    let income = 0;
    let spent = 0;
    let saved = 0;
    for (const m of months) {
      income += m.report?.current.income ?? 0;
      spent += m.report?.current.outflow ?? 0;
      // Net saving: money brought back from savings offsets what went in. A
      // negative net hides the bar, and Net carries the difference; with
      // savings left out of Net, the figure stays beside it with its sign.
      saved += (m.report?.current.saved ?? 0) - (m.report?.current.fromSavings ?? 0);
    }
    const net = income - spent - (includeSavings ? saved : 0);
    const surplusRate = income > 0 ? net / income : 0;
    return { income, spent, saved, net, surplusRate };
  }, [months, includeSavings]);

  if (isLoading) {
    return (
      <Card className={CARD_CLASS}>
        <Skeleton className="h-3 w-24" />
        <Skeleton className="mt-3 h-7 w-32" />
        <Skeleton className="mt-4 h-1.5 w-full rounded-full" />
        <Skeleton className="mt-2 h-1.5 w-full rounded-full" />
      </Card>
    );
  }

  // Left out of the net, savings don't set the scale either: a large transfer
  // would shrink the income and spending bars to slivers.
  const denom = Math.max(totals.income, totals.spent, includeSavings ? totals.saved : 0, 1);
  const incomePct = (totals.income / denom) * 100;
  const spentPct = (totals.spent / denom) * 100;
  const savedPct = (totals.saved / denom) * 100;
  const netToneClass = totals.net >= 0 ? "text-success" : "text-destructive";

  return (
    <Card className={CARD_CLASS}>
      <div className="flex items-baseline justify-between">
        <div className={LABEL_CLASS}>
          {includeSavings
            ? t("spending:whereIAm.netCashflow")
            : t("spending:whereIAm.netCashflowBeforeSavings")}
        </div>
      </div>
      <div className="mt-2 flex items-baseline justify-between gap-2">
        <div
          className={cn(
            "text-lg font-semibold tabular-nums tracking-tight md:text-xl",
            netToneClass,
          )}
        >
          {totals.net >= 0 ? "+" : "−"}
          <PrivacyAmount value={Math.abs(totals.net)} currency={currency} />
        </div>
        {totals.income > 0 && (
          <span
            className={cn(
              badgeVariants({ variant: totals.net >= 0 ? "success-subtle" : "destructive-subtle" }),
              "text-2xs tabular-nums",
            )}
          >
            {(() => {
              // Net >= 0 means money left after spending and explicit saving.
              // It is surplus/leftover cash, not the amount already saved.
              // Overspent → deficit as % of income ("by N%"). For deficits
              // greater than 100% of income the literal number ("Overspent
              // 250%") is misleading — cap the display at "by 100%+".
              const ratePct = Math.abs(totals.surplusRate) * 100;
              if (totals.net >= 0) {
                return t("spending:whereIAm.leftOver", {
                  pct: formatPercentValue(Math.min(100, ratePct), formatting, { digits: 0 }),
                });
              }
              return ratePct >= 100
                ? t("spending:whereIAm.overspentCapped")
                : t("spending:whereIAm.overspentBy", {
                    pct: formatPercentValue(ratePct, formatting, { digits: 0 }),
                  });
            })()}
          </span>
        )}
      </div>

      <div className="mt-4 space-y-2">
        <div className="text-2xs flex items-center gap-2">
          <span className="text-muted-foreground w-16 shrink-0">
            {t("spending:cashFlow.income")}
          </span>
          <div className="bg-foreground/5 h-1.5 flex-1 overflow-hidden rounded-full">
            <div
              className="bg-success/65 h-full rounded-full transition-all"
              style={{ width: `${incomePct}%` }}
            />
          </div>
          <span className="text-foreground/90 w-20 shrink-0 text-end font-semibold tabular-nums">
            <PrivacyAmount value={totals.income} currency={currency} />
          </span>
        </div>
        {totals.income === 0 && (
          <p className="text-muted-foreground/70 text-2xs ps-14 leading-snug">
            {t("spending:whereIAm.noIncome")}
          </p>
        )}
        <div className="text-2xs flex items-center gap-2">
          <span className="text-muted-foreground w-16 shrink-0">
            {t("spending:whereIAm.spent")}
          </span>
          <div className="bg-foreground/5 h-1.5 flex-1 overflow-hidden rounded-full">
            <div
              className="bg-foreground/60 h-full rounded-full transition-all"
              style={{ width: `${spentPct}%` }}
            />
          </div>
          <span className="text-foreground/90 w-20 shrink-0 text-end font-semibold tabular-nums">
            <PrivacyAmount value={totals.spent} currency={currency} />
          </span>
        </div>
        {(totals.saved > 0 || (!includeSavings && totals.saved < 0)) && (
          <div className="text-2xs flex items-center gap-2">
            <span className="text-muted-foreground w-16 shrink-0">
              {t("spending:cashFlow.netSaved")}
            </span>
            {includeSavings ? (
              <div className="bg-foreground/5 h-1.5 flex-1 overflow-hidden rounded-full">
                <div
                  className="h-full rounded-full bg-[#6B8E54]/70 transition-all"
                  style={{ width: `${savedPct}%` }}
                />
              </div>
            ) : (
              // A figure beside the net, not a bar on its scale.
              <div className="flex-1" />
            )}
            <span className="text-foreground/90 w-20 shrink-0 text-end font-semibold tabular-nums">
              {totals.saved < 0 && "−"}
              <PrivacyAmount value={Math.abs(totals.saved)} currency={currency} />
            </span>
          </div>
        )}
      </div>
    </Card>
  );
};

// ═════════════════════════════════════════════════════════════════════════
// Breakdown canvas — chips + sort + footer wrapping the table
// ═════════════════════════════════════════════════════════════════════════

type BreakdownFilter = "all" | "over" | "movers" | "no_budget";
type BreakdownSort = CategorySort;

const SORT_OPTIONS: BreakdownSort[] = ["spent", "delta", "name"];
const SORT_LABEL_KEYS: Record<BreakdownSort, string> = {
  spent: "spending:whereIAm.sortSpent",
  delta: "spending:whereIAm.sortChange",
  name: "spending:whereIAm.sortName",
};

interface BreakdownCanvasProps {
  currentReport: MonthlyReport | undefined;
  priorReport: MonthlyReport | undefined;
  budget: BudgetSnapshot | undefined;
  taxonomyCategories: TaxonomyCategory[];
  currency: string;
  range: ReportsRange;
  isLoading: boolean;
  onCategoryClick?: (categoryId: string) => void;
}

function BreakdownCanvas({
  currentReport,
  priorReport,
  budget,
  taxonomyCategories,
  currency,
  range,
  isLoading,
  onCategoryClick,
}: BreakdownCanvasProps) {
  const dateFormatting = useDateFormatting();

  const { t } = useTranslation();
  const [filter, setFilter] = useState<BreakdownFilter>("all");
  const [sort, setSort] = useState<BreakdownSort>("spent");

  // Memoize these so downstream `counts`/`filteredBreakdown` memos stay valid
  // — otherwise a fresh array on every render busts memoization.
  // The insight lists only groups that hold spending, whatever their name.
  const groupRows = useMemo(() => budget?.computed.groupRows ?? [], [budget]);
  const budgetRows = useMemo(() => groupRows.flatMap((row) => row.categories), [groupRows]);
  const breakdown = useMemo(
    () =>
      currentReport
        ? (spendingBySubcategory(
            currentReport.byDayByCategory,
            currentReport.spendingBreakdown,
            taxonomyCategories,
          ) ?? currentReport.spendingBreakdown)
        : [],
    [currentReport, taxonomyCategories],
  );
  const priorBreakdown = useMemo(() => priorReport?.spendingBreakdown ?? [], [priorReport]);

  const counts = useMemo(
    () =>
      computeFilterCounts({
        breakdown,
        priorBreakdown,
        budgetRows,
        taxonomyCategories,
      }),
    [breakdown, priorBreakdown, budgetRows, taxonomyCategories],
  );

  const filteredBreakdown = useMemo(
    () =>
      filterBreakdown({
        filter,
        breakdown,
        priorBreakdown,
        budgetRows,
        taxonomyCategories,
      }),
    [filter, breakdown, priorBreakdown, budgetRows, taxonomyCategories],
  );

  const totalCats = counts.all;
  const shownCats = useMemo(
    () => countTopLevel(filteredBreakdown, taxonomyCategories),
    [filteredBreakdown, taxonomyCategories],
  );
  // Count only excluded ids still present in the taxonomy (stale ids keep
  // filtering backend-side but shouldn't inflate the hint).
  const { excludedCategoryIds } = useSpendingSettings();
  const excludedCount = useMemo(() => {
    if (excludedCategoryIds.length === 0) return 0;
    const liveIds = new Set(taxonomyCategories.map((c) => c.id));
    return excludedCategoryIds.filter((id) => liveIds.has(id)).length;
  }, [excludedCategoryIds, taxonomyCategories]);

  const periodLabel = useMemo(
    () => buildPeriodSubtitle(range, dateFormatting),
    [range, dateFormatting],
  );

  const filterChips = useMemo<{ id: BreakdownFilter; label: string; count: number }[]>(
    () => [
      { id: "all" as const, label: t("spending:whereIAm.filterAll"), count: counts.all },
      { id: "over" as const, label: t("spending:whereIAm.filterOver"), count: counts.over },
      { id: "movers" as const, label: t("spending:whereIAm.filterMovers"), count: counts.movers },
      {
        id: "no_budget" as const,
        label: t("spending:whereIAm.filterNoBudget"),
        count: counts.noBudget,
      },
    ],
    [counts, t],
  );

  return (
    <section id="breakdown">
      <header className="mb-3 flex flex-wrap items-end justify-between gap-2">
        <div>
          <h2 className="text-foreground text-base font-semibold tracking-tight">
            {t("spending:whereIAm.spendingPlan")}
          </h2>
          <p className="text-muted-foreground text-xs">
            {t("spending:whereIAm.budgetedByCategory", { period: periodLabel })}
          </p>
        </div>
        <div className="text-muted-foreground/80 hidden items-center gap-1.5 text-xs md:inline-flex">
          <span>{t("spending:whereIAm.sortBy")}</span>
          <DropdownMenu>
            <DropdownMenuTrigger
              aria-label={t("spending:whereIAm.sortByLabel", { label: t(SORT_LABEL_KEYS[sort]) })}
              className="bg-secondary text-foreground hover:bg-secondary/80 inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium tabular-nums focus-visible:ring-1 focus-visible:ring-[var(--ring)] focus-visible:outline-none"
            >
              {t(SORT_LABEL_KEYS[sort])}
              <Icons.ChevronDown className="size-3 opacity-60" />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-35">
              {SORT_OPTIONS.map((opt) => (
                <DropdownMenuItem
                  key={opt}
                  onClick={() => setSort(opt)}
                  className={cn("text-xs", sort === opt && "font-semibold")}
                >
                  {t(SORT_LABEL_KEYS[opt])}
                  {sort === opt && <Icons.Check className="ms-auto size-3" />}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </header>

      <div
        data-no-swipe-drag
        className="scrollbar-hide -mx-2 mb-3 flex touch-pan-x gap-2 overflow-x-auto overscroll-x-contain px-2 pb-1 md:mx-0 md:flex-wrap md:overflow-visible md:px-0 md:pb-0"
      >
        {filterChips.map((chip) => {
          const active = filter === chip.id;
          return (
            <button
              key={chip.id}
              type="button"
              onClick={() => setFilter(chip.id)}
              className={cn(
                "inline-flex shrink-0 items-center gap-2 whitespace-nowrap rounded-full px-3 py-1 text-xs transition-colors",
                active
                  ? "bg-foreground text-background"
                  : "border-border/60 text-muted-foreground hover:text-foreground border bg-transparent",
              )}
            >
              <span>{chip.label}</span>
              <span
                className={cn(
                  "text-2xs rounded-full px-1.5 font-medium tabular-nums",
                  active ? "bg-background/20" : "bg-muted/60",
                )}
              >
                {chip.count}
              </span>
            </button>
          );
        })}
      </div>

      <div className="md:bg-card md:text-card-foreground md:overflow-hidden md:rounded-(--card-radius) md:border md:border-(color:--card-border) md:shadow-(--card-shadow)">
        <CategoryHierarchyTable
          breakdown={filteredBreakdown}
          priorBreakdown={priorBreakdown}
          budgetRows={budgetRows}
          groupRows={groupRows}
          taxonomyCategories={taxonomyCategories}
          sort={sort}
          currency={currency}
          isLoading={isLoading}
          onCategoryClick={onCategoryClick}
        />
        {/* Desktop footer: count + link */}
        <div className="text-muted-foreground/80 border-border/40 hidden items-center justify-between border-t px-4 py-3 text-xs md:flex">
          <span className="tabular-nums">
            {t("spending:whereIAm.categoriesShown", {
              shown: shownCats,
              total: totalCats,
              count: totalCats,
            })}
            {excludedCount > 0 && (
              <>
                {" · "}
                <Link to="/settings/spending/categories" className="hover:underline">
                  {t("spending:whereIAm.excludedInSettings", { count: excludedCount })}
                </Link>
              </>
            )}
          </span>
          <Link
            to="/activities?tab=spending"
            className="text-foreground hover:text-foreground/80 inline-flex items-center gap-1 font-medium underline-offset-4 hover:underline"
          >
            {t("spending:whereIAm.openTransactions")}
          </Link>
        </div>
        {/* Mobile footer: count + low-emphasis link */}
        <div className="text-muted-foreground/80 mt-3 flex items-center justify-between gap-3 px-1 text-xs md:hidden">
          <span className="tabular-nums">
            {t("spending:whereIAm.categoriesShown", {
              shown: shownCats,
              total: totalCats,
              count: totalCats,
            })}
            {excludedCount > 0 && (
              <>
                {" · "}
                <Link to="/settings/spending/categories" className="hover:underline">
                  {t("spending:whereIAm.excludedInSettings", { count: excludedCount })}
                </Link>
              </>
            )}
          </span>
          <Link
            to="/activities?tab=spending"
            className="text-foreground hover:text-foreground/80 inline-flex items-center gap-1 font-medium underline-offset-4 hover:underline"
          >
            {t("spending:whereIAm.openTransactions")}
          </Link>
        </div>
      </div>
    </section>
  );
}

/**
 * The period's spending per subcategory, read from the daily buckets: the
 * report's `spendingBreakdown` only has top-level categories. The table rolls
 * these rows up to the same top-level totals, and a deeper category counts
 * toward the subcategory above it, since the table has two levels.
 *
 * Only categories the top-level rows list are kept: those leave out one whose
 * spending netted to exactly zero (a float sum here can miss that) and any
 * excluded one.
 *
 * `null` while a category isn't in the taxonomy yet (still loading): its row
 * couldn't be placed under its parent, so the top-level rows stand in.
 */
function spendingBySubcategory(
  buckets: MonthlyReport["byDayByCategory"],
  topLevelRows: CategoryBreakdownRow[],
  taxonomyCategories: TaxonomyCategory[],
): CategoryBreakdownRow[] | null {
  const meta = new Map(taxonomyCategories.map((c) => [c.id, c]));
  const listed = new Set(topLevelRows.map((row) => row.categoryId));
  const rows = new Map<string, CategoryBreakdownRow>();
  for (const bucket of buckets) {
    if (bucket.taxonomyId !== SPENDING_TAXONOMY) continue;
    if (!meta.has(bucket.categoryId)) return null;
    const chain = ancestorChain(bucket.categoryId, meta);
    if (!listed.has(chain[chain.length - 1])) continue;
    const categoryId = chain[Math.max(0, chain.length - 2)];
    const row = rows.get(categoryId) ?? {
      taxonomyId: SPENDING_TAXONOMY,
      categoryId,
      amount: 0,
      count: 0,
    };
    row.amount += bucket.amount;
    row.count += bucket.count;
    rows.set(categoryId, row);
  }
  return Array.from(rows.values());
}

interface FilterCounts {
  all: number;
  over: number;
  movers: number;
  noBudget: number;
}

function computeFilterCounts({
  breakdown,
  priorBreakdown,
  budgetRows,
  taxonomyCategories,
}: {
  breakdown: CategoryBreakdownRow[];
  priorBreakdown: CategoryBreakdownRow[];
  budgetRows: BudgetCategoryRow[];
  taxonomyCategories: TaxonomyCategory[];
}): FilterCounts {
  const meta = new Map(taxonomyCategories.map((c) => [c.id, c]));
  const allocMap = new Map(budgetRows.map((a) => [a.categoryId, a.target || 0]));
  const totals = rollUpToTopLevel(breakdown, meta);
  const priorTotals = rollUpToTopLevel(priorBreakdown, meta);
  // Every listed category, also one whose refunds exceed its purchases.
  const all = countTopLevel(breakdown, taxonomyCategories);
  let over = 0;
  let movers = 0;
  let noBudget = 0;
  for (const [id, amt] of totals) {
    const budgetForTop = sumAllocationsForTop(id, meta, allocMap);
    if (budgetForTop > 0 && amt > budgetForTop) over += 1;
    const prior = priorTotals.get(id) ?? 0;
    if (prior > 0) {
      const pct = Math.abs((amt - prior) / prior) * 100;
      if (pct >= 20) movers += 1;
    }
    if (budgetForTop <= 0) noBudget += 1;
  }
  return { all, over, movers, noBudget };
}

function sumAllocationsForTop(
  topId: string,
  meta: Map<string, TaxonomyCategory>,
  allocMap: Map<string, number>,
): number {
  let total = allocMap.get(topId) ?? 0;
  for (const c of meta.values()) {
    if (c.parentId === topId) total += allocMap.get(c.id) ?? 0;
  }
  return total;
}

function filterBreakdown({
  filter,
  breakdown,
  priorBreakdown,
  budgetRows,
  taxonomyCategories,
}: {
  filter: BreakdownFilter;
  breakdown: CategoryBreakdownRow[];
  priorBreakdown: CategoryBreakdownRow[];
  budgetRows: BudgetCategoryRow[];
  taxonomyCategories: TaxonomyCategory[];
}): CategoryBreakdownRow[] {
  if (filter === "all") return breakdown;
  const meta = new Map(taxonomyCategories.map((c) => [c.id, c]));
  const allocMap = new Map(budgetRows.map((a) => [a.categoryId, a.target || 0]));
  const totals = rollUpToTopLevel(breakdown, meta);
  const priorTotals = rollUpToTopLevel(priorBreakdown, meta);
  const allowed = new Set<string>();
  for (const [topId, amt] of totals) {
    const budgetForTop = sumAllocationsForTop(topId, meta, allocMap);
    if (filter === "over" && budgetForTop > 0 && amt > budgetForTop) allowed.add(topId);
    if (filter === "no_budget" && budgetForTop <= 0) allowed.add(topId);
    if (filter === "movers") {
      const prior = priorTotals.get(topId) ?? 0;
      if (prior > 0 && Math.abs((amt - prior) / prior) * 100 >= 20) allowed.add(topId);
    }
  }
  return breakdown.filter((r) => allowed.has(topCategoryId(r.categoryId, meta)));
}

/** Subtitle copy that reflects the active range, not just the start month. */
function buildPeriodSubtitle(
  range: ReportsRange,
  formatting: Pick<FormattingApi, "formatCalendarDate">,
): string {
  const sameMonth =
    range.start.getFullYear() === range.end.getFullYear() &&
    range.start.getMonth() === range.end.getMonth();
  const lastDayOfMonth = new Date(
    range.start.getFullYear(),
    range.start.getMonth() + 1,
    0,
  ).getDate();
  const isFullCalendarMonth =
    sameMonth && range.start.getDate() === 1 && range.end.getDate() === lastDayOfMonth;
  if (isFullCalendarMonth) return formatMonthName(range.start, formatting);
  if (range.days <= 45)
    return `${formatMonthDay(range.start, formatting)} → ${formatMonthDay(range.end, formatting)}`;
  const start = formatMonthName(range.start, formatting);
  const end = formatMonthName(range.end, formatting);
  const sameYear = range.start.getFullYear() === range.end.getFullYear();
  return sameYear
    ? `${start} → ${end}`
    : `${start} ${range.start.getFullYear()} → ${end} ${range.end.getFullYear()}`;
}

function countTopLevel(
  rows: CategoryBreakdownRow[],
  taxonomyCategories: TaxonomyCategory[],
): number {
  const meta = new Map(taxonomyCategories.map((c) => [c.id, c]));
  const tops = new Set<string>();
  for (const r of rows) tops.add(topCategoryId(r.categoryId, meta));
  return tops.size;
}
