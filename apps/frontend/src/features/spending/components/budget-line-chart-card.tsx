import { useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { DashboardCard } from "@/components/dashboard-card";
import { DashboardSectionLink } from "@/components/dashboard-section";
import { cn } from "@/lib/utils";
import {
  Icons,
  PrivacyAmount,
  Skeleton,
  useAmountFormatting,
  useBalancePrivacy,
  useDateFormatting,
} from "@wealthfolio/ui";

import type { BudgetCategoryRow, BudgetPace, PaceStatus } from "../types/budget";
import { CategoryIcon, type CategoryMetaMap } from "./category-chips";

type Status = "ok" | "warn" | "over";
interface PacePoint {
  day: number;
  value: number;
}
interface BudgetToday {
  year: number;
  month: number;
  day: number;
}

const SPENDING_TAXONOMY = "spending_categories";
// The status comes from the backend pace (`budget::pacing`), shared with the
// rings, the Insights page and the health status — never re-derived here.
const STATUS_FROM_PACE: Record<PaceStatus, Status> = {
  on_track: "ok",
  approaching: "warn",
  over: "over",
};

function parseMonthKey(value: string | null | undefined): { year: number; month: number } | null {
  if (!value || !/^\d{4}-(0[1-9]|1[0-2])$/.test(value)) return null;
  const [year, month] = value.split("-").map(Number);
  return { year, month };
}

const STATUS_ACCENTS: Record<
  Status,
  {
    lineColor: string;
    pillBg: string;
    accent: string;
    Icon: typeof Icons.AlertCircle;
    labelKey: string;
  }
> = {
  over: {
    lineColor: "var(--destructive)",
    pillBg: "var(--destructive)",
    accent: "var(--destructive)",
    Icon: Icons.AlertTriangle,
    labelKey: "spending:budgetChart.overBudget",
  },
  warn: {
    lineColor: "var(--status-warn)",
    pillBg: "var(--status-warn)",
    accent: "var(--status-warn)",
    Icon: Icons.AlertCircle,
    labelKey: "spending:budgetChart.trendingHigh",
  },
  ok: {
    lineColor: "var(--success)",
    pillBg: "var(--success)",
    accent: "var(--success)",
    Icon: Icons.CheckCircle ?? Icons.AlertCircle,
    labelKey: "spending:budgetChart.onTrack",
  },
};

export function BudgetLineChartCard({
  monthKey,
  today,
  isCurrentMonth,
  onPreviousMonth,
  onNextMonth,
  canGoNextMonth,
  activityRange,
  pace,
  planned,
  budgetState,
  currency,
  allocations,
  categoriesMeta,
}: {
  monthKey: string;
  today: BudgetToday;
  isCurrentMonth: boolean;
  onPreviousMonth: () => void;
  onNextMonth: () => void;
  canGoNextMonth: boolean;
  activityRange: { from: string; to: string };
  /** Month pace from the budget snapshot (`computed.pace`). */
  pace: BudgetPace | null;
  /**
   * The month's planned spending, before rollover. Decides whether the month
   * has a budget at all; `pace.available` (which a negative carry can bring to
   * zero or below) drives the status and amounts.
   */
  planned?: number;
  /**
   * Whether the month's budget snapshot is still loading or failed to load,
   * so neither reads as a month without a budget.
   */
  budgetState?: "loading" | "error";
  currency: string;
  allocations: BudgetCategoryRow[];
  categoriesMeta: CategoryMetaMap;
}) {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();
  const { isBalanceHidden } = useBalancePrivacy();

  const { t } = useTranslation();
  const target = pace?.available ?? 0;
  const spent = pace?.spent ?? 0;
  const live = pace?.live ?? isCurrentMonth;
  // All hooks must run unconditionally — the `target <= 0` early return below
  // sits between hooks otherwise, which trips "Rendered more hooks than during
  // the previous render" when a target is added or cleared.
  const monthMeta = useMemo(() => {
    const parts = parseMonthKey(monthKey) ?? today;
    const year = parts.year;
    const month = parts.month;
    const daysInMonth = pace?.totalDays ?? new Date(year, month, 0).getDate();
    const dayOfMonth =
      pace?.elapsedDays ?? (isCurrentMonth ? Math.min(today.day, daysInMonth) : daysInMonth);
    return {
      dayOfMonth,
      daysInMonth,
      shortLabel: dateFormatting
        .formatCalendarDate(
          { year, month, day: 1 },
          { calendar: "gregory", month: "short", year: "numeric" },
        )
        .toUpperCase(),
    };
  }, [monthKey, isCurrentMonth, dateFormatting, today, pace?.totalDays, pace?.elapsedDays]);
  const { dayOfMonth, daysInMonth } = monthMeta;

  const cumulative = useMemo(
    () => (pace?.spentCurve ?? []).map((value, index) => ({ day: index + 1, value })),
    [pace?.spentCurve],
  );

  const rings = useMemo(() => {
    // Rings measure spending against its budget; savings goals are not limits.
    return allocations
      .filter((al) => al.taxonomyId === SPENDING_TAXONOMY)
      .map((al) => {
        const t = al.target || 0;
        // Rollover carried in changes what the month can spend, as `remaining`
        // does: a category funded only by its carry still gets a ring.
        const available = t + al.rolloverIn;
        if (t <= 0 && available <= 0) return null;
        const meta = categoriesMeta.get(al.categoryId);
        // A net refund stays signed in the tooltip, as `remaining` is; only the
        // arc's fraction can't go below zero.
        const s = al.actual;
        // Before a once-a-month category's due day, the ring says when it's due.
        const dueDay =
          al.pacing === "monthly_on_day" && al.dueDay ? Math.min(al.dueDay, daysInMonth) : null;
        return {
          id: al.categoryId,
          categoryId: al.categoryId,
          name: meta?.name ?? al.categoryId,
          color: meta?.color ?? null,
          icon: meta?.icon ?? null,
          available,
          spent: s,
          remaining: al.remaining,
          pct: available > 0 ? Math.max(0, s) / available : 1,
          status: al.paceStatus ?? "on_track",
          dueDay: live && dueDay !== null && dayOfMonth < dueDay ? dueDay : null,
        };
      })
      .filter((r): r is NonNullable<typeof r> => r !== null)
      .sort((x, y) => y.pct - x.pct);
  }, [allocations, categoriesMeta, daysInMonth, dayOfMonth, live]);

  // Chart geometry derived from target — captured here so actualPath useMemo
  // can depend on stable primitives instead of recomputing each render.
  const chartW = 320;
  const chartH = 110;
  const padL = 0;
  const padR = 0;
  const padT = 24;
  const padB = 14;
  const innerW = chartW - padL - padR;
  const innerH = chartH - padT - padB;
  const expectedCurve = pace?.expectedCurve;
  // A negative carry with no spending can leave every value at zero; keep a
  // positive scale so the chart's coordinates stay finite.
  // The spent curve can peak above the month's net total (a purchase later
  // refunded), so its points bound the scale too.
  const yMax =
    Math.max(target, spent, ...cumulative.map((point) => point.value), ...(expectedCurve ?? [0])) *
      1.05 || 1;
  // Refunds can take cumulative spending below zero; the scale reaches down
  // to the lowest plotted value so the spent line stays inside the chart.
  const yMin = Math.min(0, ...cumulative.map((point) => point.value), ...(expectedCurve ?? [0]));
  const yForVal = useCallback(
    (v: number) => padT + (1 - (v - yMin) / (yMax - yMin)) * innerH,
    [padT, yMin, yMax, innerH],
  );

  const actualPath = useMemo(() => {
    if (!cumulative.length || yMax <= 0) return "";
    const xForDay = (day: number) => padL + ((day - 1) / Math.max(1, daysInMonth - 1)) * innerW;
    return toSvgPath(cumulative, xForDay, yForVal);
  }, [cumulative, daysInMonth, innerW, padL, yMax, yForVal]);

  // The expected line steps up on each once-a-month due day and follows the
  // historical (or even) curve for the rest. The backend gives one value per
  // day, so it is drawn as steps: a bill due on day 15 rises on day 15, not
  // along a slope from day 14.
  const targetPacePath = useMemo(() => {
    // Drawn whenever the backend sends a curve, even when carry leaves nothing
    // available: the bills it schedules are still due.
    if (!expectedCurve?.length || yMax <= 0) return "";
    const xForDay = (day: number) => padL + ((day - 1) / Math.max(1, daysInMonth - 1)) * innerW;
    return toSvgPath(expectedStepPoints(expectedCurve), xForDay, yForVal);
  }, [expectedCurve, daysInMonth, innerW, padL, yMax, yForVal]);

  const forecast = pace?.projected ?? 0;
  const headerAction = (
    <BudgetCardHeaderActions
      monthLabel={monthMeta.shortLabel}
      monthKey={monthKey}
      onPreviousMonth={onPreviousMonth}
      onNextMonth={onNextMonth}
      canGoNextMonth={canGoNextMonth}
    />
  );

  if (budgetState) {
    return (
      <DashboardCard title={t("spending:budgetChart.monthlyBudget")} action={headerAction}>
        {budgetState === "loading" ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-muted-foreground text-center text-sm">
            {t("spending:budgetChart.loadError")}
          </p>
        )}
      </DashboardCard>
    );
  }

  // A category funded only by its rollover still has a ring to show.
  if ((planned ?? target) <= 0 && rings.length === 0) {
    return (
      <DashboardCard
        title={t("spending:budgetChart.monthlyBudget")}
        action={headerAction}
        className="text-center"
      >
        <p className="text-muted-foreground text-sm">{t("spending:budgetChart.noTarget")}</p>
        <Link
          to={`/spending/budget?month=${monthKey}`}
          className="text-foreground mt-2 inline-flex text-xs underline-offset-4 hover:underline"
        >
          {t("spending:budgetChart.setBudget")}
        </Link>
      </DashboardCard>
    );
  }

  const remaining = Math.max(0, target - spent);
  const overBy = spent - target;
  const status: Status = pace ? STATUS_FROM_PACE[pace.status] : "ok";
  const isOver = status === "over";
  const forecastReliable = live && (pace?.projectionReliable ?? false);
  const forecastDelta = forecast - target;
  const willOverspend = forecastReliable && forecastDelta > 0;

  // The badge compares spending so far with the expected line at today, so a
  // future-dated activity doesn't count yet.
  const spentToDate = pace?.spentCurve.at(-1) ?? spent;
  const gapVsPace = spentToDate - (pace?.expectedToDate ?? 0);
  const aheadOfPace = gapVsPace <= 0;

  const a = STATUS_ACCENTS[status];
  const { Icon } = a;
  const statusLabel = !live && !isOver ? t("spending:budgetChart.underBudget") : t(a.labelKey);

  const xForDay = (day: number) => padL + ((day - 1) / Math.max(1, daysInMonth - 1)) * innerW;

  const paceX1 = xForDay(1);
  const paceY1 = yForVal(0);
  const paceX2 = xForDay(daysInMonth);
  const paceY2 = yForVal(target);

  const endX = cumulative.length ? xForDay(cumulative[cumulative.length - 1].day) : padL;
  const endY = cumulative.length ? yForVal(cumulative[cumulative.length - 1].value) : padT + innerH;

  const gapAbs = Math.abs(gapVsPace);
  const pillAmount = (value: number) =>
    isBalanceHidden ? "••••" : amountFormatting.formatCompactAmount(value, currency);
  const gapLabel = live
    ? isOver
      ? t("spending:budgetChart.overBudgetAmount", { amount: pillAmount(overBy) })
      : aheadOfPace
        ? t("spending:budgetChart.underBudgetAmount", { amount: pillAmount(gapAbs) })
        : t("spending:budgetChart.overPaceAmount", { amount: pillAmount(gapAbs) })
    : isOver
      ? t("spending:budgetChart.overBudgetAmount", { amount: pillAmount(overBy) })
      : t("spending:budgetChart.leftAmount", { amount: pillAmount(remaining) });

  const pillLeftPctRaw = (endX / chartW) * 100;
  const pillLeftPct = Math.min(78, Math.max(8, pillLeftPctRaw - 4));
  // Near the right edge, anchor the badge to the endpoint and grow leftward so
  // it never overflows the card.
  const pillFlip = pillLeftPctRaw > 55;
  const pillTopPx = Math.max(0, endY - 28);

  return (
    <DashboardCard title={t("spending:budgetChart.monthlyBudget")} action={headerAction}>
      <div className="flex items-center gap-2">
        <Icon className="h-4 w-4 shrink-0" style={{ color: a.accent }} />
        <span className="text-foreground text-sm font-semibold">{statusLabel}</span>
        <span className="text-muted-foreground/70 ms-auto text-xs tabular-nums">
          {live
            ? t("spending:budgetChart.dayOf", { day: dayOfMonth, total: daysInMonth })
            : t("spending:budgetChart.closed")}
        </span>
      </div>

      <div className="mt-3">
        {live && willOverspend && forecastDelta > target * 0.05 ? (
          <>
            <div className="text-foreground text-2xl font-bold tracking-tight tabular-nums">
              <PrivacyAmount value={forecast} currency={currency} />{" "}
              <span className="text-muted-foreground/70 text-base font-medium">
                {t("spending:budgetChart.forecastLower")}
              </span>
            </div>
            <div className="text-destructive mt-0.5 inline-flex items-center gap-1 text-xs font-semibold tabular-nums">
              <Icons.ArrowUp className="h-3 w-3" />
              <PrivacyAmount value={forecastDelta} currency={currency} />{" "}
              {t("spending:budgetChart.overBudgetLower")}
            </div>
            <div className="text-muted-foreground/80 mt-0.5 text-xs tabular-nums">
              <PrivacyAmount value={remaining} currency={currency} />{" "}
              {t("spending:budgetChart.leftTodayOf")}{" "}
              <PrivacyAmount value={target} currency={currency} />{" "}
              {t("spending:budgetChart.budgetedThisMonth")}
            </div>
          </>
        ) : !live ? (
          <>
            <div className="text-foreground text-2xl font-bold tracking-tight tabular-nums">
              <PrivacyAmount value={spent} currency={currency} />{" "}
              <span className="text-muted-foreground/70 text-base font-medium">
                {t("spending:budgetChart.spentLower")}
              </span>
            </div>
            <div
              className={cn(
                "mt-0.5 inline-flex items-center gap-1 text-xs font-semibold tabular-nums",
                isOver ? "text-destructive" : "text-success",
              )}
            >
              <PrivacyAmount value={isOver ? overBy : remaining} currency={currency} />{" "}
              {isOver
                ? t("spending:budgetChart.overBudgetLower")
                : t("spending:budgetChart.leftLower")}
            </div>
            <div className="text-muted-foreground/80 mt-0.5 text-xs tabular-nums">
              {t("spending:budgetChart.ofLower")}{" "}
              <PrivacyAmount value={target} currency={currency} />{" "}
              {t("spending:budgetChart.budgetedLower")}
            </div>
          </>
        ) : (
          <>
            <div className="text-foreground text-2xl font-bold tracking-tight tabular-nums">
              <PrivacyAmount value={isOver ? overBy : remaining} currency={currency} />{" "}
              <span className="text-muted-foreground/70 text-base font-medium">
                {isOver ? t("spending:budgetChart.overLower") : t("spending:budgetChart.leftLower")}
              </span>
            </div>
            <div className="text-muted-foreground/80 text-xs tabular-nums">
              {t("spending:budgetChart.ofLower")}{" "}
              <PrivacyAmount value={target} currency={currency} />{" "}
              {t("spending:budgetChart.budgetedThisMonth")}
            </div>
          </>
        )}
      </div>

      <div className="relative mt-4 w-full">
        <svg
          viewBox={`0 0 ${chartW} ${chartH}`}
          preserveAspectRatio="none"
          className="block h-27.5 w-full"
        >
          {targetPacePath ? (
            <path
              d={targetPacePath}
              fill="none"
              stroke="var(--muted-foreground)"
              strokeOpacity={0.35}
              strokeDasharray="3 4"
              strokeWidth={1.25}
              strokeLinecap="round"
              strokeLinejoin="round"
              vectorEffect="non-scaling-stroke"
            />
          ) : (
            <line
              x1={paceX1}
              y1={paceY1}
              x2={paceX2}
              y2={paceY2}
              stroke="var(--muted-foreground)"
              strokeOpacity={0.35}
              strokeDasharray="3 4"
              strokeWidth={1.25}
              vectorEffect="non-scaling-stroke"
            />
          )}
          {actualPath && (
            <path
              d={actualPath}
              fill="none"
              stroke={a.lineColor}
              strokeWidth={2.5}
              strokeLinecap="round"
              strokeLinejoin="round"
              vectorEffect="non-scaling-stroke"
            />
          )}
        </svg>
        {cumulative.length > 0 && (
          // Rendered as HTML rather than an SVG <circle> so it stays round: the
          // SVG uses preserveAspectRatio="none", which would stretch a circle
          // into an ellipse.
          <div
            className="bg-card absolute h-[0.5625rem] w-[0.5625rem] rounded-full"
            style={{
              left: `${pillLeftPctRaw}%`,
              top: `${endY}px`,
              transform: "translate(-50%, -50%)",
              border: `2.5px solid ${a.lineColor}`,
            }}
          />
        )}
        {cumulative.length > 0 && (
          <div
            className="text-2xs absolute rounded-full px-2 py-0.5 font-semibold whitespace-nowrap tabular-nums shadow-sm"
            style={{
              left: `${pillFlip ? pillLeftPctRaw : pillLeftPct}%`,
              top: `${pillTopPx}px`,
              transform: pillFlip ? "translateX(calc(-100% - 6px))" : undefined,
              backgroundColor: a.pillBg,
              color: "var(--card)",
            }}
          >
            {gapLabel}
          </div>
        )}
      </div>
      {/* The plot runs left to right in every language, so its day axis does too. */}
      <div
        dir="ltr"
        className="text-muted-foreground/70 text-2xs mt-1 flex justify-between tabular-nums"
      >
        <span>{t("spending:budgetChart.dayN", { day: 1 })}</span>
        <span>{t("spending:budgetChart.dayN", { day: daysInMonth })}</span>
      </div>

      <div className="border-border mt-4 grid grid-cols-2 gap-3 border-t pt-3 text-xs">
        <div>
          <div className="text-muted-foreground/70 text-2xs tracking-wide uppercase">
            {live ? t("spending:budgetChart.spentSoFar") : t("spending:budgetChart.spentUpper")}
          </div>
          <div className="text-foreground text-sm font-semibold tabular-nums">
            <PrivacyAmount value={spent} currency={currency} />
          </div>
        </div>
        <div className="text-end">
          <div className="text-muted-foreground/70 text-2xs tracking-wide uppercase">
            {live ? t("spending:budgetChart.forecastUpper") : t("spending:budgetChart.result")}
          </div>
          {live ? (
            <div
              className={cn(
                "text-sm font-semibold tabular-nums",
                forecastReliable
                  ? willOverspend
                    ? "text-destructive"
                    : "text-foreground"
                  : "text-muted-foreground/60",
              )}
            >
              {forecastReliable ? <PrivacyAmount value={forecast} currency={currency} /> : "—"}
            </div>
          ) : (
            <div
              className={cn(
                "text-sm font-semibold tabular-nums",
                isOver ? "text-destructive" : "text-foreground",
              )}
            >
              <PrivacyAmount value={isOver ? overBy : remaining} currency={currency} />
            </div>
          )}
          <div className="text-muted-foreground/60 text-2xs">
            {live
              ? forecastReliable
                ? t("spending:budgetChart.atCurrentPace")
                : t("spending:budgetChart.moreDataNeeded")
              : isOver
                ? t("spending:budgetChart.overBudgetLower")
                : t("spending:budgetChart.leftLower")}
          </div>
        </div>
      </div>

      <div className="border-border mt-5 border-t pt-4">
        <div className="mb-3 flex items-center justify-between">
          <span className="text-muted-foreground/80 text-2xs font-semibold tracking-wide uppercase">
            {t("spending:budgetChart.byCategory")}
          </span>
          <BudgetManageLink monthKey={monthKey} />
        </div>
        {rings.length === 0 ? (
          <div className="text-muted-foreground py-2 text-center text-xs">
            {t("spending:budgetBars.noBudgets")}{" "}
            <Link
              to="/settings/spending/setup"
              className="hover:text-foreground underline-offset-4 hover:underline"
            >
              {t("spending:budgetBars.setOne")}
            </Link>
          </div>
        ) : (
          <div
            data-no-swipe-drag
            className="scrollbar-hide -mx-1 flex min-w-0 touch-pan-x gap-3 !overflow-x-auto overscroll-x-contain px-1 pb-1 [-webkit-overflow-scrolling:touch]"
            style={{
              maskImage: "linear-gradient(to right, black calc(100% - 32px), transparent 100%)",
              WebkitMaskImage:
                "linear-gradient(to right, black calc(100% - 32px), transparent 100%)",
            }}
          >
            {rings.map((r) => (
              <BudgetRing key={r.id} ring={r} currency={currency} activityRange={activityRange} />
            ))}
          </div>
        )}
      </div>
    </DashboardCard>
  );
}

/** Day-by-day values as a step line: each day holds the previous value, then rises. */
function expectedStepPoints(curve: number[]): PacePoint[] {
  return curve.flatMap((value, index) =>
    index === 0
      ? [{ day: 1, value }]
      : [
          { day: index + 1, value: curve[index - 1] },
          { day: index + 1, value },
        ],
  );
}

function toSvgPath(
  points: PacePoint[],
  xForDay: (day: number) => number,
  yForVal: (value: number) => number,
): string {
  if (!points.length) return "";
  return (
    "M " +
    points.map((p) => `${xForDay(p.day).toFixed(2)} ${yForVal(p.value).toFixed(2)}`).join(" L ")
  );
}

function BudgetCardHeaderActions({
  monthLabel,
  monthKey,
  onPreviousMonth,
  onNextMonth,
  canGoNextMonth,
}: {
  monthLabel: string;
  monthKey: string;
  onPreviousMonth: () => void;
  onNextMonth: () => void;
  canGoNextMonth: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-1.5">
      <div className="bg-muted/60 inline-flex items-center rounded-full p-0.5">
        <button
          type="button"
          onClick={onPreviousMonth}
          className="hover:bg-background flex h-6 w-6 items-center justify-center rounded-full transition-colors"
          aria-label={t("spending:budgetChart.previousBudgetMonth")}
        >
          <Icons.ChevronLeft className="h-3.5 w-3.5 rtl:rotate-180" />
        </button>
        <span className="text-foreground text-2xs min-w-18.5 px-1 text-center font-medium tabular-nums">
          {monthLabel}
        </span>
        <button
          type="button"
          onClick={onNextMonth}
          disabled={!canGoNextMonth}
          className="hover:bg-background disabled:text-muted-foreground/40 flex h-6 w-6 items-center justify-center rounded-full transition-colors disabled:cursor-not-allowed"
          aria-label={t("spending:budgetChart.nextBudgetMonth")}
        >
          <Icons.ChevronRight className="h-3.5 w-3.5 rtl:rotate-180" />
        </button>
      </div>
      <BudgetManageLink monthKey={monthKey} />
    </div>
  );
}

const BudgetManageLink = ({ monthKey }: { monthKey: string }) => {
  const { t } = useTranslation();
  return (
    <DashboardSectionLink to={`/spending/budget?month=${monthKey}`}>
      {t("spending:budgetChart.manage")}
    </DashboardSectionLink>
  );
};

export function BudgetRing({
  ring,
  currency,
  activityRange,
}: {
  ring: {
    categoryId: string;
    name: string;
    color: string | null;
    icon: string | null;
    /** Target + rollover carried in. */
    available: number;
    spent: number;
    /** Target + rollover carried in − spent, as the budget snapshot reports it. */
    remaining: number;
    pct: number;
    status: PaceStatus;
    /** Set while a once-a-month category's due day is still ahead. */
    dueDay: number | null;
  };
  currency: string;
  activityRange: { from: string; to: string };
}) {
  const formatting = useAmountFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const isOver = ring.status === "over";
  const ringColor = isOver
    ? "var(--destructive)"
    : ring.status === "approaching"
      ? "var(--status-warn)"
      : "var(--success)";
  const displayAmount = Math.abs(ring.remaining);

  const size = 56;
  const stroke = 4;
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  const fillPct = Math.min(1, ring.pct);
  const dash = `${c * fillPct} ${c}`;

  return (
    <Link
      to={`/activities?tab=spending&category=${encodeURIComponent(ring.categoryId)}&from=${
        activityRange.from
      }&to=${activityRange.to}`}
      className="hover:bg-muted/40 flex w-20 min-w-0 shrink-0 flex-col items-center gap-1 rounded-md px-1 py-1 transition-colors"
      title={`${ring.name}: ${
        isBalanceHidden
          ? "•••• / ••••"
          : `${formatting.formatAmount(ring.spent, currency, false)} / ${formatting.formatAmount(ring.available, currency, false)}`
      }`}
    >
      <div className="relative" style={{ width: size, height: size }}>
        <svg width={size} height={size} className="-rotate-90">
          <circle
            cx={size / 2}
            cy={size / 2}
            r={r}
            fill="none"
            stroke={ringColor}
            strokeOpacity={0.22}
            strokeWidth={stroke}
          />
          <circle
            cx={size / 2}
            cy={size / 2}
            r={r}
            fill="none"
            stroke={ringColor}
            strokeWidth={stroke}
            strokeLinecap="round"
            strokeDasharray={dash}
          />
        </svg>
        <div
          className="absolute inset-0 flex items-center justify-center"
          style={{ color: ring.color ?? ringColor }}
        >
          <CategoryIcon icon={ring.icon} fallback={ring.name} className="h-5 w-5" />
        </div>
      </div>
      <div
        className="text-foreground max-w-full truncate text-xs font-semibold whitespace-nowrap tabular-nums"
        title={isBalanceHidden ? undefined : formatting.formatAmount(displayAmount, currency)}
      >
        {isBalanceHidden ? "••••" : formatting.formatCompactAmount(displayAmount, currency)}
      </div>
      <div
        className={cn(
          "text-2xs uppercase tracking-wide",
          isOver ? "text-destructive" : "text-muted-foreground/70",
        )}
      >
        {isOver
          ? t("spending:budgetChart.overLower")
          : ring.dueDay !== null
            ? t("spending:budgetChart.dueOn", { day: ring.dueDay })
            : t("spending:budgetChart.leftLower")}
      </div>
    </Link>
  );
}
