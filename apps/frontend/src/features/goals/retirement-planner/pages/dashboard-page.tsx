import type { Holding, RetirementOverview, RetirementTrajectoryPoint } from "@/lib/types";
import {
  AnimatedToggleGroup,
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Skeleton,
  useNumberFormatting,
  Spinner,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Tooltip, TooltipContent, TooltipTrigger } from "@wealthfolio/ui/components/ui/tooltip";
import { useCallback, useMemo, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import {
  COVERAGE_COLORS,
  RetirementCoverageChart,
  type CoverageProjectionPoint,
} from "../components/retirement-coverage-chart";
import {
  CHART_COLORS,
  PROJECTED_CHART_COLORS,
  RetirementChart,
  type ChartPoint,
} from "../components/retirement-portfolio-chart";
import { RetirementSnapshotTable } from "../components/retirement-snapshot-table";
import { SidebarConfigurator } from "../components/sidebar-configurator";
import {
  ValueModeToggle,
  ValueModeTooltip,
  type ChartValueMode,
} from "../components/value-mode-toggle";
import {
  boundedInflationFactor,
  coverageTimingLabel,
  deriveRetirementReadiness,
  incomeAgeRangeLabel,
  incomeEndAge,
  coverageChartStartAge,
  coverageChartYear,
  rowAsFullYear,
  incomeStreamMonthlyAmount,
  isIncomeActiveAtAge,
  modeLabel,
  projectedAnnualExpenseNominalAtAge,
  resolveCoverageAnnualNominalValues,
  resolveFundedProgress,
  resolvePortfolioDrawRate,
  type PlannerMode,
} from "../lib/dashboard-math";
import {
  countsWhileSaving,
  expenseAgeRangeLabel,
  expenseItems,
  isExpenseActiveAtAge,
  isOneTime,
} from "../lib/expense-items";
import type { GoalMilestone } from "../lib/goal-milestones";
import { planCalendar, yearsUntilRow } from "../lib/plan-adapter";
import type { RetirementPlan } from "../types";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { usePrivateAmountFormatting } from "../hooks/use-private-amount-formatting";

interface Props {
  plan: RetirementPlan;
  portfolioData: {
    holdings: Holding[];
    totalValue: number;
    isLoading: boolean;
    error: Error | null;
  };
  isLoading: boolean;
  plannerMode?: PlannerMode;
  onSavePlan?: (plan: RetirementPlan, plannerMode?: PlannerMode) => Promise<unknown> | void;
  onNavigateToTab?: (tab: string) => void;
  valuationNotice?: React.ReactNode;
  retirementOverview?: RetirementOverview;
  retirementOverviewError?: Error | null;
  retirementOverviewIsFetching?: boolean;
  onRetryOverview?: () => void;
  goalId?: string;
  dcLinkedAccountIds?: string[];
  goalMilestones?: GoalMilestone[];
  onOpenGoal?: (goalId: string) => void;
  /** Today in the user's timezone, which places the plan's rows in the calendar. */
  today?: Date;
}

type CoverageView = "at-retirement" | "over-time";

// ─── Chart types & helpers ───────────────────────────────────────

// Warm olive palette for income streams (coverage bar + row dots).
// Values come from --fi-stream-N CSS variables which swap between light/dark themes.
const INCOME_STREAM_COLORS = [
  "var(--fi-stream-1)",
  "var(--fi-stream-2)",
  "var(--fi-stream-3)",
  "var(--fi-stream-4)",
  "var(--fi-stream-5)",
];

function RetirementAnalysisPendingColumn({ error }: { error: Error | null }) {
  const { t } = useTranslation();
  if (error) {
    return (
      <div className="space-y-6">
        <Alert variant="destructive">
          <Icons.AlertTriangle />
          <AlertTitle>{t("goals:dashboard.pending.failed_to_load")}</AlertTitle>
          <AlertDescription className="text-xs">{error.message}</AlertDescription>
        </Alert>
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <Card className="overflow-hidden">
        <CardContent className="px-7 py-6">
          <div className="mb-5 flex items-start gap-3">
            <span className="bg-muted/60 flex size-8 shrink-0 items-center justify-center rounded-full">
              <Spinner className="text-muted-foreground size-4" />
            </span>
            <div className="min-w-0">
              <p className="text-sm font-semibold">{t("goals:dashboard.pending.calculating")}</p>
              <p className="text-muted-foreground mt-1 max-w-xl text-sm leading-relaxed">
                {t("goals:dashboard.pending.calculating_help")}
              </p>
            </div>
          </div>
          <Skeleton className="mb-3 h-8 w-[82%] rounded-md" />
          <Skeleton className="mb-6 h-8 w-[58%] rounded-md" />
          <Skeleton className="mb-5 h-3 w-full rounded-full" />
          <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
            {Array.from({ length: 4 }).map((_, index) => (
              <div key={index} className="space-y-2">
                <Skeleton className="h-3 w-16 rounded" />
                <Skeleton className="h-5 w-20 rounded" />
              </div>
            ))}
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="pb-2">
          <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div className="space-y-1.5">
              <Skeleton className="h-3 w-40 rounded" />
              <Skeleton className="h-4 w-32 rounded" />
            </div>
            <Skeleton className="h-8 w-40 rounded-md" />
          </div>
        </CardHeader>
        <CardContent className="px-2 sm:px-6">
          <Skeleton className="h-64 w-full rounded-md" />
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="pb-2">
          <div className="space-y-1.5">
            <Skeleton className="h-3 w-32 rounded" />
            <Skeleton className="h-4 w-48 rounded" />
          </div>
        </CardHeader>
        <CardContent className="space-y-5 px-2 sm:px-6">
          <Skeleton className="h-48 w-full rounded-md" />
          <Skeleton className="h-3 w-full rounded-full" />
        </CardContent>
      </Card>

      <Card>
        <CardHeader className="pb-2">
          <Skeleton className="h-4 w-40 rounded" />
        </CardHeader>
        <CardContent className="space-y-2">
          {Array.from({ length: 5 }).map((_, index) => (
            <div key={index} className="flex items-center gap-3">
              <Skeleton className="h-3 w-10 rounded" />
              <Skeleton className="h-3 flex-1 rounded" />
              <Skeleton className="h-3 w-16 rounded" />
              <Skeleton className="h-3 w-16 rounded" />
            </div>
          ))}
        </CardContent>
      </Card>
    </div>
  );
}

// ─── Main component ──────────────────────────────────────────────

export default function DashboardPage({
  plan,
  portfolioData,
  plannerMode = "fire",
  onSavePlan,
  valuationNotice,
  retirementOverview,
  retirementOverviewError,
  retirementOverviewIsFetching,
  onRetryOverview,
  goalId,
  dcLinkedAccountIds,
  goalMilestones = [],
  onOpenGoal,
  today,
}: Props) {
  const formatting = usePrivateAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const { t } = useTranslation();
  const L = modeLabel(plannerMode, t);
  const isTraditionalMode = plannerMode === "traditional";
  const { totalValue, error } = portfolioData;
  const portfolioNow = retirementOverview?.portfolioNow ?? totalValue;
  const currency = plan.currency;
  const [chartValueMode, setChartValueMode] = useState<ChartValueMode>("real");
  const [coverageView, setCoverageView] = useState<CoverageView>("at-retirement");
  const [selectedAge, setSelectedAge] = useState<number | null>(null);
  const [reviewGoalId, setReviewGoalId] = useState<string | null>(null);
  const [showGoalMilestones, setShowGoalMilestones] = useState(true);
  const sidebarKey = useMemo(
    () => `${goalId}:${plannerMode}:${JSON.stringify(plan)}`,
    [goalId, plan, plannerMode],
  );
  const valueModeLabel =
    chartValueMode === "real"
      ? t("goals:dashboard.value_mode.todays_value")
      : t("goals:dashboard.value_mode.nominal");
  const calendar = useMemo(
    () => planCalendar(plan.personal, today ?? new Date()),
    [plan.personal, today],
  );
  const toTodayValueAtAge = useCallback(
    (value: number, age: number) =>
      value / boundedInflationFactor(plan.investment.inflationRate, yearsUntilRow(calendar, age)),
    [plan.investment.inflationRate, calendar],
  );
  const scaleForModeAtAge = useCallback(
    (value: number, age: number) => {
      if (chartValueMode === "nominal") return value;
      return toTodayValueAtAge(value, age);
    },
    [chartValueMode, toTodayValueAtAge],
  );

  // All numbers come from the backend DTO
  const targetReconciliation = retirementOverview?.targetReconciliation;
  const fallbackInflationFactorToGoal = boundedInflationFactor(
    plan.investment.inflationRate,
    yearsUntilRow(calendar, plan.personal.targetRetirementAge),
  );
  const inflationFactorToGoal =
    targetReconciliation?.inflationFactorToTarget ?? fallbackInflationFactorToGoal;
  const targetNominalAtGoal =
    targetReconciliation?.requiredCapitalNominal ??
    retirementOverview?.requiredCapitalAtGoalAge ??
    0;
  const targetTodayAtGoal =
    targetReconciliation?.requiredCapitalTodayValue ?? targetNominalAtGoal / inflationFactorToGoal;
  const targetAtGoalDisplay =
    chartValueMode === "nominal" ? targetNominalAtGoal : targetTodayAtGoal;
  // An amount needed today, so it reads the same in both value modes.
  const coastAmount = retirementOverview?.coastAmountToday ?? 0;
  const fiAge = retirementOverview?.fiAge ?? null;
  const retirementStartAge = retirementOverview?.retirementStartAge ?? null;
  const suggestedAge = retirementOverview?.suggestedGoalAgeIfUnchanged ?? null;
  const requiredCapitalReachable = retirementOverview?.requiredCapitalReachable ?? true;
  // Effective FI age: genuine FI age, or the accumulation-only suggested age for display
  const effectiveFiAge = fiAge ?? suggestedAge;
  const progress = resolveFundedProgress(
    retirementOverview?.progress,
    portfolioNow,
    targetTodayAtGoal,
  );
  const milestonePortfolioDisplay =
    chartValueMode === "nominal" ? portfolioNow * inflationFactorToGoal : portfolioNow;

  const fireAgeForBudget = retirementStartAge ?? plan.personal.targetRetirementAge;
  // The year the coverage card shows: a retirement year picked on the card or the chart,
  // else the first. A picked year is shown as core settled it.
  // The coverage card and chart show a year's rates, and the first row can cover only
  // what is left of this year.
  const coverageTrajectory = useMemo(
    () => (retirementOverview?.trajectory ?? []).map((pt) => rowAsFullYear(plan, pt)),
    [plan, retirementOverview?.trajectory],
  );
  const retirementYears = useMemo(
    () => coverageTrajectory.filter((pt) => pt.phase === "fire"),
    [coverageTrajectory],
  );
  const selectedYear =
    selectedAge === null ? undefined : retirementYears.find((pt) => pt.age === selectedAge);
  const coverageAge = selectedYear?.age ?? fireAgeForBudget;
  const selectCoverageAge = (age: number) => setSelectedAge(age === fireAgeForBudget ? null : age);
  const coverageYearIndex = retirementYears.findIndex((pt) => pt.age === coverageAge);
  const coverageExpenseItems = useMemo(() => expenseItems(plan.expenses), [plan.expenses]);
  const coverageIncomeStreams = plan.incomeStreams;

  // Budget from backend DTO
  const budget = retirementOverview?.budgetBreakdown;
  const totalBudget = budget?.totalMonthlyBudget ?? 0;
  const budgetStreams = selectedYear
    ? (selectedYear.incomeByStream ?? []).map((payment) => ({
        streamId: payment.streamId,
        label: plan.incomeStreams.find((s) => s.id === payment.streamId)?.label ?? "",
        monthlyAmount: payment.amount / 12,
      }))
    : (budget?.incomeStreams ?? []);
  const effectiveTaxRate = budget?.effectiveTaxRate ?? 0;
  const fallbackMonthlyIncome = budgetStreams.reduce(
    (sum, stream) => sum + stream.monthlyAmount,
    0,
  );
  const coverageSnapshot = coverageTrajectory.find((pt) => pt.age === coverageAge);
  // A one-time amount landing in that year is listed on its own row. The card then
  // shows the recurring budget instead of the year's totals, which include it. A year
  // that is not paid in full keeps the engine's figures, so the gap stays visible.
  // The budget the overview sends follows the same rule (`first_year_paid` in dto.rs):
  // recurring only for a year paid in full, the whole year otherwise.
  const oneTimeInSnapshotYear =
    coverageExpenseItems.some(
      (item) => isOneTime(item) && isExpenseActiveAtAge(item, coverageAge),
    ) ||
    coverageIncomeStreams.some(
      (stream) =>
        isOneTime({ startAge: stream.startAge, endAge: incomeEndAge(stream) }) &&
        isIncomeActiveAtAge(stream, coverageAge),
    );
  const restateCoverageYear =
    !selectedYear &&
    oneTimeInSnapshotYear &&
    coverageSnapshot?.phase === "fire" &&
    !((coverageSnapshot.annualShortfall ?? 0) > 0);
  const coverageYear = restateCoverageYear ? undefined : coverageSnapshot;
  const {
    annualSpendingNominal: coverageAnnualSpendingNominal,
    annualIncomeNominal: coverageAnnualIncomeNominal,
    annualPortfolioGapNominal: coverageAnnualPortfolioGapNominal,
    annualGrossWithdrawalNominal: coverageAnnualGrossWithdrawalNominal,
    annualEstimatedTaxesNominal: coverageAnnualEstimatedTaxesNominal,
  } = resolveCoverageAnnualNominalValues({
    snapshot: coverageYear,
    totalMonthlyBudget: totalBudget,
    fallbackMonthlyIncome,
    effectiveTaxRate,
  });
  const coverageAnnualSpendingToday = toTodayValueAtAge(coverageAnnualSpendingNominal, coverageAge);
  const coverageAnnualIncomeToday = toTodayValueAtAge(coverageAnnualIncomeNominal, coverageAge);
  const coverageAnnualPortfolioGapToday = toTodayValueAtAge(
    coverageAnnualPortfolioGapNominal,
    coverageAge,
  );
  const coverageAnnualEstimatedTaxesToday = toTodayValueAtAge(
    coverageAnnualEstimatedTaxesNominal,
    coverageAge,
  );
  const coverageAnnualSpending =
    chartValueMode === "nominal" ? coverageAnnualSpendingNominal : coverageAnnualSpendingToday;
  const coverageAnnualIncome =
    chartValueMode === "nominal" ? coverageAnnualIncomeNominal : coverageAnnualIncomeToday;
  const coverageAnnualPortfolioGap =
    chartValueMode === "nominal"
      ? coverageAnnualPortfolioGapNominal
      : coverageAnnualPortfolioGapToday;
  const coverageAnnualEstimatedTaxes =
    chartValueMode === "nominal"
      ? coverageAnnualEstimatedTaxesNominal
      : coverageAnnualEstimatedTaxesToday;
  const coverageSpendingMonthly = coverageAnnualSpending / 12;
  // An income's share of the spending the card shows, which is the year's own total
  // when the card keeps a short year.
  const coverageIncomeShare = (monthlyNominal: number) =>
    coverageAnnualSpendingNominal > 0 ? (monthlyNominal * 12) / coverageAnnualSpendingNominal : 0;
  const coverageEstimatedTaxesMonthly = coverageAnnualEstimatedTaxes / 12;
  const coverageIncomeAppliedAnnual = Math.min(coverageAnnualSpending, coverageAnnualIncome);
  const coveragePortfolioAppliedAnnual = Math.min(
    Math.max(0, coverageAnnualSpending - coverageIncomeAppliedAnnual),
    coverageAnnualPortfolioGap,
  );
  // The engine says what a retirement year leaves unpaid, in that year's money. Without
  // its figure the page subtracts, to the cent so that rounding is not shown as a gap.
  const coverageIncomeAppliedNominal = Math.min(
    coverageAnnualSpendingNominal,
    coverageAnnualIncomeNominal,
  );
  const coverageUnfundedNominal =
    (coverageYear?.phase === "fire" ? coverageYear.annualShortfall : undefined) ??
    Math.round(
      (coverageAnnualSpendingNominal -
        coverageIncomeAppliedNominal -
        Math.min(
          coverageAnnualSpendingNominal - coverageIncomeAppliedNominal,
          coverageAnnualPortfolioGapNominal,
        )) *
        100,
    ) / 100;
  const coverageShortfallAnnual =
    chartValueMode === "nominal"
      ? coverageUnfundedNominal
      : toTodayValueAtAge(coverageUnfundedNominal, coverageAge);
  const coveragePortfolioAppliedMonthly = coveragePortfolioAppliedAnnual / 12;
  const coverageShortfallMonthly = coverageShortfallAnnual / 12;
  const coverageIncomePct =
    coverageAnnualSpending > 0
      ? Math.min(100, Math.max(0, (coverageIncomeAppliedAnnual / coverageAnnualSpending) * 100))
      : 0;
  const coveragePortfolioPct =
    coverageAnnualSpending > 0
      ? Math.min(
          100 - coverageIncomePct,
          Math.max(0, (coveragePortfolioAppliedAnnual / coverageAnnualSpending) * 100),
        )
      : 0;
  const coverageShortfallPct =
    coverageAnnualSpending > 0
      ? Math.min(100, Math.max(0, (coverageShortfallAnnual / coverageAnnualSpending) * 100))
      : 0;
  const coveragePortfolioValueAtAge = coverageSnapshot?.portfolioStart ?? 0;
  const coveragePortfolioDrawRate = resolvePortfolioDrawRate({
    requiredCapitalReachable,
    portfolioValueAtAge: coveragePortfolioValueAtAge,
    grossWithdrawalAtAge: coverageAnnualGrossWithdrawalNominal,
    annualIncomeAtAge: coverageAnnualIncomeNominal,
    annualSpendingAtAge: coverageAnnualSpendingNominal,
    portfolioEndAtAge: coverageSnapshot?.portfolioEnd,
  });
  const nextIncomeStartAge =
    coverageIncomeStreams
      .filter((stream) => stream.startAge > coverageAge)
      .reduce<number | null>(
        (earliest, stream) =>
          earliest === null ? stream.startAge : Math.min(earliest, stream.startAge),
        null,
      ) ?? null;

  const hasPensionFunds = plan.incomeStreams.some(
    (s) => s.streamType === "dc" && ((s.currentValue ?? 0) > 0 || (s.monthlyContribution ?? 0) > 0),
  );

  // Chart data from backend trajectory
  const chartData: ChartPoint[] = useMemo(() => {
    if (!retirementOverview?.trajectory?.length) return [];
    return retirementOverview.trajectory.map((pt) => ({
      age: pt.age,
      portfolio: scaleForModeAtAge(Math.max(0, pt.portfolioStart), pt.age),
      portfolioStart: scaleForModeAtAge(Math.max(0, pt.portfolioStart), pt.age),
      portfolioEnd: scaleForModeAtAge(Math.max(0, pt.portfolioEnd), pt.age),
      target:
        pt.requiredCapital == null ? undefined : scaleForModeAtAge(pt.requiredCapital, pt.age),
      withdrawal: scaleForModeAtAge(pt.netWithdrawalFromPortfolio, pt.age),
      phase: pt.phase,
      annualContribution: scaleForModeAtAge(pt.annualContribution, pt.age),
      annualIncome: scaleForModeAtAge(pt.annualIncome, pt.age),
      annualExpenses: scaleForModeAtAge(pt.plannedExpenses ?? pt.annualExpenses, pt.age),
      netChange:
        scaleForModeAtAge(Math.max(0, pt.portfolioEnd), pt.age) -
        scaleForModeAtAge(Math.max(0, pt.portfolioStart), pt.age),
      yearFraction: pt.yearFraction,
    }));
  }, [retirementOverview?.trajectory, scaleForModeAtAge]);

  const coverageProjectionData: CoverageProjectionPoint[] = useMemo(() => {
    if (!coverageTrajectory.length) return [];
    const coverageStartAge = coverageChartStartAge(
      coverageTrajectory,
      plan.personal.targetRetirementAge,
    );
    return coverageTrajectory
      .filter((pt) => pt.age >= coverageStartAge && pt.age <= plan.personal.planningHorizonAge)
      .map((pt) => {
        const year = coverageChartYear(plan, pt, calendar);
        return {
          label: t("goals:dashboard.age_label", { age: pt.age }),
          age: pt.age,
          plannedSpending: scaleForModeAtAge(year.plannedSpending, pt.age),
          retirementIncome: scaleForModeAtAge(year.retirementIncome, pt.age),
          portfolioWithdrawal: scaleForModeAtAge(year.portfolioWithdrawal, pt.age),
          shortfall: scaleForModeAtAge(year.shortfall, pt.age),
          taxes: scaleForModeAtAge(year.taxes, pt.age),
        };
      });
  }, [plan, coverageTrajectory, scaleForModeAtAge, t, calendar]);

  const coverageProjectionTicks = useMemo(() => {
    if (coverageProjectionData.length === 0) return [];

    const firstAge = coverageProjectionData[0].age;
    const lastAge = coverageProjectionData[coverageProjectionData.length - 1].age;
    const span = Math.max(1, lastAge - firstAge);
    const step = Math.max(1, Math.ceil(span / 5));
    const ticks = new Set<number>([firstAge, lastAge, fireAgeForBudget]);

    const firstSteppedAge = Math.ceil(firstAge / step) * step;
    for (let age = firstSteppedAge; age <= lastAge; age += step) {
      ticks.add(age);
    }

    return [...ticks].sort((a, b) => a - b);
  }, [coverageProjectionData, fireAgeForBudget]);

  // Year-by-year table: all years from backend trajectory
  const allSnapshots: RetirementTrajectoryPoint[] = useMemo(() => {
    return retirementOverview?.trajectory ?? [];
  }, [retirementOverview?.trajectory]);
  const incomeStartAges = useMemo(
    () => new Set(plan.incomeStreams.map((s) => s.startAge)),
    [plan.incomeStreams],
  );

  const isFinanciallyIndependent =
    !isTraditionalMode &&
    effectiveFiAge != null &&
    // The backend compares the portfolio with the amount needed to retire today.
    (retirementOverview?.fiReached ?? false);
  const yearsFromDesired =
    effectiveFiAge != null ? effectiveFiAge - plan.personal.targetRetirementAge : null;
  const traditionalStatus = retirementOverview?.successStatus;
  const spendingShortfallAge = retirementOverview?.spendingShortfallAge ?? null;
  const savingShortfallAge = retirementOverview?.savingShortfallAge ?? null;
  const firstUnfundedAge = retirementOverview
    ? [retirementOverview.failureAge, spendingShortfallAge]
        .filter((age): age is number => typeof age === "number")
        .reduce<number | null>(
          (earliest, age) => (earliest == null ? age : Math.min(earliest, age)),
          null,
        )
    : null;
  const readiness = deriveRetirementReadiness(
    {
      overview: retirementOverview,
      plannerMode,
      isFinanciallyIndependent,
      effectiveFiAge,
      desiredAge: plan.personal.targetRetirementAge,
      horizonAge: plan.personal.planningHorizonAge,
    },
    t,
  );
  const heroHealth =
    retirementOverview?.status === "achieved"
      ? "on_track"
      : (retirementOverview?.status ?? "not_applicable");
  const heroGuidance = readiness.body;

  const reviewAccounts = goalId && (
    <button
      type="button"
      aria-haspopup="dialog"
      className="text-muted-foreground hover:text-foreground text-xs underline underline-offset-4"
      onClick={() => setReviewGoalId(goalId)}
    >
      {t("goals:funding.review_accounts")}
    </button>
  );

  // Keep the editor in the same keyed grid when the status banner or analysis changes.
  const sidebar = (
    <div className="space-y-4 lg:col-span-1 lg:self-start">
      <SidebarConfigurator
        key={sidebarKey}
        plan={plan}
        currency={currency}
        plannerMode={plannerMode}
        onSavePlan={onSavePlan}
        retirementOverview={retirementOverview}
        goalId={goalId}
        dcLinkedAccountIds={dcLinkedAccountIds}
        fundingReviewOpen={reviewGoalId === goalId}
        onCloseFundingReview={() => setReviewGoalId(null)}
      />
    </div>
  );

  if (valuationNotice || !retirementOverview || retirementOverviewError || error) {
    return (
      <div className="space-y-6">
        <div key="planner" className="grid grid-cols-1 gap-6 lg:grid-cols-3">
          <div className="space-y-3 lg:col-span-2">
            {valuationNotice ?? (
              <RetirementAnalysisPendingColumn error={retirementOverviewError ?? error} />
            )}
            {(valuationNotice || retirementOverviewError || error) && (
              <div className="flex flex-wrap items-center justify-center gap-3">
                {!valuationNotice && retirementOverviewError && onRetryOverview && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    onClick={onRetryOverview}
                    disabled={retirementOverviewIsFetching}
                  >
                    {retirementOverviewIsFetching && <Spinner className="size-3" />}
                    {t("common:retry")}
                  </Button>
                )}
                {reviewAccounts}
              </div>
            )}
          </div>
          {sidebar}
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-6">
      {retirementOverviewIsFetching && (
        <div className="bg-muted/20 text-muted-foreground flex items-center gap-2 rounded-lg border px-3 py-2 text-xs">
          <Spinner className="size-3.5" />
          {t("goals:dashboard.recalculating")}
        </div>
      )}

      {/* Two-column layout: main + sidebar */}
      <div key="planner" className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        {/* ── Main column ── */}
        <div className="space-y-6 lg:col-span-2">
          {/* Verdict — the hero. Sentence-style headline with inline status. */}
          {(() => {
            const statusAccent =
              heroHealth === "on_track"
                ? "text-success"
                : heroHealth === "at_risk"
                  ? "text-warning"
                  : "text-destructive";
            const goalShortfallNominal =
              targetReconciliation?.shortfallNominal ?? retirementOverview.shortfallAtGoalAge;
            const goalShortfallToday =
              targetReconciliation?.shortfallTodayValue ??
              retirementOverview.shortfallAtGoalAge / inflationFactorToGoal;
            const goalShortfall =
              chartValueMode === "nominal" ? goalShortfallNominal : goalShortfallToday;
            const goalSurplusNominal = retirementOverview.surplusAtGoalAge;
            const goalSurplusToday = goalSurplusNominal / inflationFactorToGoal;
            const goalSurplus =
              chartValueMode === "nominal" ? goalSurplusNominal : goalSurplusToday;
            const portfolioAtTargetToday =
              targetReconciliation?.portfolioAtTargetTodayValue ??
              retirementOverview.portfolioAtGoalAge / inflationFactorToGoal;
            const portfolioAtTargetNominal =
              targetReconciliation?.portfolioAtTargetNominal ??
              retirementOverview.portfolioAtGoalAge;
            const portfolioAtTarget =
              chartValueMode === "nominal" ? portfolioAtTargetNominal : portfolioAtTargetToday;
            const monthlyContribLabel = t("goals:dashboard.coverage.amount_per_mo", {
              amount: formatting.formatCompactAmount(plan.investment.monthlyContribution, currency),
            });
            const annualBudgetToday =
              targetReconciliation?.plannedAnnualExpensesTodayValue ?? totalBudget * 12;
            const annualBudgetNominal =
              targetReconciliation?.plannedAnnualExpensesNominal ??
              totalBudget * 12 * inflationFactorToGoal;
            const annualBudget =
              chartValueMode === "nominal" ? annualBudgetNominal : annualBudgetToday;
            const annualBudgetLabel = formatting.formatCompactAmount(annualBudget, currency);
            // Both in today's money, so the marker stays put when the value mode changes.
            const coastPct =
              targetTodayAtGoal > 0 ? Math.min(100, (coastAmount / targetTodayAtGoal) * 100) : 0;
            const traditionalBadge =
              traditionalStatus === "depleted"
                ? t("goals:dashboard.badge.runs_short")
                : traditionalStatus === "shortfall"
                  ? t("goals:dashboard.badge.shortfall")
                  : traditionalStatus === "overfunded"
                    ? t("goals:dashboard.badge.surplus")
                    : t("goals:dashboard.badge.on_track");

            return (
              <Card className="overflow-hidden">
                <CardContent className="px-7 py-5">
                  <div className="mb-2.5 flex flex-wrap items-center justify-between gap-3">
                    <div className="flex flex-wrap items-center gap-3">
                      {heroHealth === "on_track" ? (
                        <Badge
                          variant="default"
                          className="text-2xs bg-success hover:bg-success gap-1.5"
                        >
                          <span className="h-1.5 w-1.5 rounded-full bg-white/90" />
                          {isTraditionalMode
                            ? traditionalBadge
                            : isFinanciallyIndependent
                              ? t("goals:dashboard.badge.fi_reached")
                              : t("goals:dashboard.badge.on_track")}
                        </Badge>
                      ) : heroHealth === "at_risk" ? (
                        <Badge
                          variant="secondary"
                          className="text-2xs text-warning-subtle-foreground gap-1.5"
                        >
                          <span className="bg-warning h-1.5 w-1.5 rounded-full" />
                          {isTraditionalMode
                            ? traditionalBadge
                            : yearsFromDesired != null && yearsFromDesired > 0
                              ? t("goals:dashboard.badge.years_late", { count: yearsFromDesired })
                              : t("goals:dashboard.badge.at_risk")}
                        </Badge>
                      ) : (
                        <Badge variant="destructive" className="text-2xs gap-1.5">
                          <span className="h-1.5 w-1.5 rounded-full bg-white/90" />
                          {isTraditionalMode
                            ? traditionalBadge
                            : yearsFromDesired != null && yearsFromDesired > 0
                              ? t("goals:dashboard.badge.years_late", { count: yearsFromDesired })
                              : t("goals:dashboard.badge.never_reaches_fi", {
                                  age: plan.personal.planningHorizonAge,
                                })}
                        </Badge>
                      )}
                    </div>
                    <div className="ms-auto flex items-center gap-2">
                      <ValueModeToggle value={chartValueMode} onChange={setChartValueMode} />
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <button
                              type="button"
                              className="text-muted-foreground/70 hover:text-foreground inline-flex rounded-full transition-colors"
                              aria-label={t("goals:dashboard.value_mode.explained_aria")}
                            />
                          }
                        >
                          <Icons.Info className="h-3.5 w-3.5" />
                        </TooltipTrigger>
                        <TooltipContent className="max-w-xs text-xs">
                          <div className="font-semibold">
                            {t("goals:dashboard.value_mode.todays_value")}
                          </div>
                          <p className="text-background/70 mt-1">
                            {t("goals:dashboard.value_mode.todays_value_tip")}
                          </p>
                          <div className="mt-3 font-semibold">
                            {t("goals:dashboard.value_mode.nominal")}
                          </div>
                          <p className="text-background/70 mt-1">
                            {t("goals:dashboard.value_mode.nominal_tip")}
                          </p>
                        </TooltipContent>
                      </Tooltip>
                    </div>
                  </div>

                  {/* Sentence-style verdict */}
                  <h1 className="max-w-[95%] font-serif text-2xl leading-[1.15] font-normal tracking-tight">
                    {isTraditionalMode ? (
                      traditionalStatus === "shortfall" &&
                      spendingShortfallAge != null &&
                      goalShortfall <= 0 ? (
                        <>
                          {t("goals:dashboard.verdict.spending_gap_prefix")}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {t("goals:dashboard.verdict.age", { age: spendingShortfallAge })}
                          </span>
                          <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.spending_gap_suffix", {
                              age: plan.personal.planningHorizonAge,
                            })}
                          </span>
                        </>
                      ) : traditionalStatus === "shortfall" &&
                        savingShortfallAge != null &&
                        goalShortfall <= 0 ? (
                        <>
                          {t("goals:dashboard.verdict.bill_unpaid_prefix")}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {t("goals:dashboard.verdict.age", { age: savingShortfallAge })}
                          </span>
                          <span className="text-muted-foreground font-sans text-sm font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.bill_unpaid_suffix")}
                          </span>
                        </>
                      ) : traditionalStatus === "shortfall" ? (
                        <>
                          {t("goals:dashboard.verdict.short_prefix", {
                            age: plan.personal.targetRetirementAge,
                          })}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {formatting.formatCompactAmount(goalShortfall, currency)}
                          </span>
                          <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.short_suffix", {
                              age: plan.personal.planningHorizonAge,
                            })}
                          </span>
                        </>
                      ) : traditionalStatus === "depleted" ? (
                        <>
                          {t("goals:dashboard.verdict.depleted_prefix")}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {t("goals:dashboard.verdict.age", {
                              age: retirementOverview.failureAge ?? firstUnfundedAge,
                            })}
                          </span>
                          <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.depleted_suffix", {
                              age: plan.personal.targetRetirementAge,
                            })}
                          </span>
                        </>
                      ) : goalSurplus > 0 ? (
                        <>
                          {t("goals:dashboard.verdict.surplus_prefix", {
                            age: plan.personal.targetRetirementAge,
                          })}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {formatting.formatCompactAmount(goalSurplus, currency)}
                          </span>
                          <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.surplus_suffix")}
                          </span>
                        </>
                      ) : (
                        <>
                          {t("goals:dashboard.verdict.on_track_prefix")}{" "}
                          <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                            {t("goals:dashboard.verdict.age", {
                              age: plan.personal.targetRetirementAge,
                            })}
                          </span>
                          <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                            {" "}
                            {t("goals:dashboard.verdict.on_track_suffix")}
                          </span>
                        </>
                      )
                    ) : isFinanciallyIndependent ? (
                      <>
                        {t("goals:dashboard.verdict.fi_reached_prefix")}{" "}
                        <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                          {t("goals:dashboard.verdict.financial_independence")}
                        </span>
                        <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                          {" "}
                          {t("goals:dashboard.verdict.fi_reached_suffix")}
                        </span>
                      </>
                    ) : effectiveFiAge != null ? (
                      <Trans
                        t={t}
                        i18nKey="goals:dashboard.verdict.fi_projected"
                        values={{ age: effectiveFiAge }}
                        components={{
                          age: <span className={`font-medium ${statusAccent} whitespace-nowrap`} />,
                        }}
                      />
                    ) : (
                      <>
                        {t("goals:dashboard.verdict.not_reachable_prefix")}{" "}
                        <span className={`font-medium ${statusAccent} whitespace-nowrap`}>
                          {t("goals:dashboard.verdict.age", {
                            age: plan.personal.planningHorizonAge,
                          })}
                        </span>
                        <span className="text-muted-foreground font-sans text-[0.6em] font-normal italic">
                          {" "}
                          {t("goals:dashboard.verdict.not_reachable_suffix")}
                        </span>
                      </>
                    )}
                  </h1>

                  <p className="text-muted-foreground mt-2 max-w-155 text-sm leading-relaxed xl:max-w-4xl">
                    <Trans
                      t={t}
                      i18nKey={
                        !requiredCapitalReachable
                          ? "goals:dashboard.summary.unavailable"
                          : isTraditionalMode
                            ? "goals:dashboard.summary.traditional"
                            : "goals:dashboard.summary.fire"
                      }
                      values={{
                        contribution: monthlyContribLabel,
                        age: isTraditionalMode
                          ? plan.personal.targetRetirementAge
                          : plan.personal.planningHorizonAge,
                        balance: formatting.formatCompactAmount(portfolioAtTarget, currency),
                        target: formatting.formatCompactAmount(targetAtGoalDisplay, currency),
                        budget: annualBudgetLabel,
                      }}
                      components={{
                        contribution: <span className="text-foreground tabular-nums" />,
                        balance: (
                          <ValueModeTooltip
                            valueMode={chartValueMode}
                            currency={currency}
                            todayValue={portfolioAtTargetToday}
                            nominalValue={portfolioAtTargetNominal}
                          >
                            {null}
                          </ValueModeTooltip>
                        ),
                        target: (
                          <ValueModeTooltip
                            valueMode={chartValueMode}
                            currency={currency}
                            todayValue={targetTodayAtGoal}
                            nominalValue={targetNominalAtGoal}
                          >
                            {null}
                          </ValueModeTooltip>
                        ),
                        budget: (
                          <ValueModeTooltip
                            valueMode={chartValueMode}
                            currency={currency}
                            todayValue={annualBudgetToday}
                            nominalValue={annualBudgetNominal}
                          >
                            {null}
                          </ValueModeTooltip>
                        ),
                      }}
                    />
                    {requiredCapitalReachable &&
                      !isTraditionalMode &&
                      goalShortfall > 0 &&
                      yearsFromDesired != null &&
                      yearsFromDesired > 0 && (
                        <>
                          {" "}
                          {t("goals:dashboard.summary.youre_short")}{" "}
                          <ValueModeTooltip
                            valueMode={chartValueMode}
                            currency={currency}
                            todayValue={goalShortfallToday}
                            nominalValue={goalShortfallNominal}
                          >
                            <span className="text-warning font-medium tabular-nums">
                              {formatting.formatCompactAmount(goalShortfall, currency)}
                            </span>
                          </ValueModeTooltip>{" "}
                          {t("goals:dashboard.summary.at_age", {
                            age: plan.personal.targetRetirementAge,
                          })}
                        </>
                      )}
                  </p>

                  {/* Progress bar — portfolio vs. target with Coast FIRE marker */}
                  <div className="mt-4">
                    <div className="mb-1.5 flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
                      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
                        <span className="text-muted-foreground text-2xs tracking-wider uppercase">
                          {t("goals:dashboard.progress.portfolio_today")}
                        </span>
                        <span className="text-sm font-semibold tabular-nums">
                          {formatting.formatCompactAmount(
                            retirementOverview.portfolioNow,
                            currency,
                          )}
                        </span>
                        {reviewAccounts}
                      </div>
                      <div className="flex items-baseline gap-2">
                        <Tooltip>
                          <TooltipTrigger
                            render={
                              <span className="text-muted-foreground text-2xs cursor-help tracking-wider uppercase underline decoration-dotted underline-offset-2" />
                            }
                          >
                            {isTraditionalMode
                              ? t("goals:dashboard.progress.required_at_age", {
                                  age: plan.personal.targetRetirementAge,
                                })
                              : t("goals:dashboard.progress.target_at_age", {
                                  age: plan.personal.targetRetirementAge,
                                })}
                          </TooltipTrigger>
                          <TooltipContent className="max-w-xs text-xs">
                            {isTraditionalMode
                              ? t("goals:dashboard.progress.capital_needed_tip_traditional", {
                                  valueLabel: valueModeLabel,
                                })
                              : t("goals:dashboard.progress.capital_needed_tip_fire", {
                                  valueLabel: valueModeLabel,
                                })}
                          </TooltipContent>
                        </Tooltip>
                        {requiredCapitalReachable ? (
                          <ValueModeTooltip
                            valueMode={chartValueMode}
                            currency={currency}
                            todayValue={targetTodayAtGoal}
                            nominalValue={targetNominalAtGoal}
                          >
                            <span className="text-sm font-semibold tabular-nums">
                              {formatting.formatCompactAmount(targetAtGoalDisplay, currency)}
                            </span>
                          </ValueModeTooltip>
                        ) : (
                          <span className="text-muted-foreground text-sm font-semibold">
                            {t("goals:dashboard.progress.not_available")}
                          </span>
                        )}
                      </div>
                    </div>
                    <div className="bg-muted/60 relative h-2.5 overflow-hidden rounded-md border">
                      <div
                        className="bg-success absolute inset-y-0 start-0 transition-[width] duration-500"
                        style={{ width: `${Math.min(progress * 100, 100)}%` }}
                      />
                      {!isTraditionalMode &&
                        requiredCapitalReachable &&
                        targetTodayAtGoal > 0 &&
                        coastAmount > 0 && (
                          <div
                            className="bg-foreground/55 absolute -top-0.5 -bottom-0.5 w-[2px]"
                            style={{ insetInlineStart: `${coastPct}%` }}
                            title={t("goals:dashboard.milestone.coast_fire")}
                          />
                        )}
                    </div>
                    <div className="text-muted-foreground text-2xs mt-1 flex justify-between">
                      <span className="tabular-nums">
                        {t(
                          // The nominal target beside it is in the goal year's money.
                          chartValueMode === "nominal"
                            ? "goals:dashboard.progress.funded_pct_todays_money"
                            : "goals:dashboard.progress.funded_pct",
                          { pct: numberFormatting.formatPercent(progress, { digits: 1 }) },
                        )}
                      </span>
                      {!isTraditionalMode && (
                        <span className="tabular-nums">
                          ▲ {L.coast} {formatting.formatCompactAmount(coastAmount, currency)}
                        </span>
                      )}
                    </div>
                  </div>

                  {/* A bill left unpaid before retirement is said here: the verdict
                      above is about the age, which it does not change. */}
                  {!isTraditionalMode &&
                    heroGuidance &&
                    (readiness.problem === "bill-unpaid" ||
                      (!isFinanciallyIndependent && yearsFromDesired == null)) && (
                      <p
                        className={`mt-4 border-t pt-4 text-xs ${
                          heroHealth === "on_track"
                            ? "text-success-subtle-foreground"
                            : heroHealth === "at_risk"
                              ? "text-warning-subtle-foreground"
                              : "text-destructive"
                        }`}
                      >
                        {heroGuidance}
                      </p>
                    )}
                </CardContent>
              </Card>
            );
          })()}

          {/* Retirement projection chart */}
          {chartData.length > 2 && (
            <Card>
              <CardHeader className="pb-2">
                <div className="flex flex-col gap-3 sm:flex-row sm:flex-wrap sm:items-start sm:justify-between">
                  <div>
                    <div className="text-muted-foreground text-2xs mb-0.5 font-semibold tracking-wider uppercase">
                      {t("goals:dashboard.chart.projection_age_range", {
                        start: calendar.firstAge,
                        end: plan.personal.planningHorizonAge,
                      })}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <CardTitle className="text-sm">
                        {t("goals:dashboard.chart.portfolio_trajectory")}
                      </CardTitle>
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <button
                              type="button"
                              className="text-muted-foreground/70 hover:text-foreground inline-flex rounded-full transition-colors"
                              aria-label={t("goals:dashboard.chart.portfolio_trajectory_aria")}
                            />
                          }
                        >
                          <Icons.Info className="h-3.5 w-3.5" />
                        </TooltipTrigger>
                        <TooltipContent className="max-w-sm text-xs">
                          {isTraditionalMode
                            ? t("goals:dashboard.chart.trajectory_tip_traditional")
                            : t("goals:dashboard.chart.trajectory_tip_fire")}
                        </TooltipContent>
                      </Tooltip>
                    </div>
                  </div>
                  <div className="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
                    <span className="flex items-center gap-1.5">
                      <span
                        className="block h-0 w-4 border-b-[2px]"
                        style={{
                          borderColor:
                            readiness.tone === "good"
                              ? PROJECTED_CHART_COLORS.onTrack.stroke
                              : PROJECTED_CHART_COLORS.offTrack.stroke,
                        }}
                      />
                      {t("goals:dashboard.chart.projected")}
                    </span>
                    <Tooltip>
                      <TooltipTrigger
                        render={
                          <span className="flex cursor-help items-center gap-1.5 underline decoration-dotted underline-offset-2" />
                        }
                      >
                        <svg viewBox="0 0 24 4" aria-hidden="true" className="h-1 w-6 shrink-0">
                          <line
                            x1="1"
                            y1="2"
                            x2="23"
                            y2="2"
                            stroke={CHART_COLORS.reference}
                            strokeWidth="1.5"
                            strokeDasharray="6 4"
                            strokeLinecap="round"
                          />
                        </svg>
                        {t("goals:dashboard.chart.required")}
                      </TooltipTrigger>
                      <TooltipContent className="max-w-xs text-xs">
                        {isTraditionalMode
                          ? t("goals:dashboard.chart.required_tip_traditional")
                          : t("goals:dashboard.chart.required_tip_fire")}
                      </TooltipContent>
                    </Tooltip>
                    {goalMilestones.length > 0 && (
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <button
                              type="button"
                              aria-pressed={showGoalMilestones}
                              onClick={() => setShowGoalMilestones((shown) => !shown)}
                              className={`flex items-center gap-1.5 underline decoration-dotted underline-offset-2 transition-opacity ${
                                showGoalMilestones ? "" : "opacity-50"
                              }`}
                            />
                          }
                        >
                          <span
                            aria-hidden="true"
                            className="block h-3 w-3 rounded-full border-[1.5px] border-dashed"
                            style={{ borderColor: CHART_COLORS.muted }}
                          />
                          {t("goals:portfolio_chart.goal_milestones")}
                        </TooltipTrigger>
                        <TooltipContent className="max-w-xs text-xs">
                          {t("goals:portfolio_chart.goal_milestones_tip")}{" "}
                          {t("goals:portfolio_chart.goal_milestones_toggle")}
                        </TooltipContent>
                      </Tooltip>
                    )}
                  </div>
                </div>
              </CardHeader>
              <CardContent className="px-2 sm:px-6">
                <RetirementChart
                  data={chartData}
                  currency={currency}
                  retirementAge={plan.personal.targetRetirementAge}
                  projectedFireAge={effectiveFiAge}
                  valueMode={chartValueMode}
                  plannerMode={plannerMode}
                  projectedIsOnTrack={readiness.tone === "good"}
                  goalMilestones={showGoalMilestones ? goalMilestones : []}
                  onOpenGoal={onOpenGoal}
                />
              </CardContent>
            </Card>
          )}

          {/* Milestone strip — Coast FIRE / Lean FIRE / FI / Fat FIRE */}
          {plannerMode === "fire" && targetAtGoalDisplay > 0 && (
            <Card className="p-0">
              <div className="grid grid-cols-2 divide-x divide-y sm:grid-cols-4 sm:divide-y-0">
                {[
                  {
                    key: "coast",
                    label: L.coast,
                    value: coastAmount,
                    hint: t("goals:dashboard.milestone.coast_hint"),
                    tip: t("goals:dashboard.milestone.coast_tip"),
                    // Compared with today's portfolio, not the one restated at the goal age.
                    portfolio: portfolioNow,
                    reached: retirementOverview?.coastReached,
                  },
                  {
                    key: "lean",
                    label: t("goals:dashboard.milestone.lean_fire"),
                    value:
                      retirementOverview?.leanRequiredCapitalAtGoalAge == null
                        ? null
                        : chartValueMode === "nominal"
                          ? retirementOverview.leanRequiredCapitalAtGoalAge
                          : retirementOverview.leanRequiredCapitalAtGoalAge / inflationFactorToGoal,
                    hint: t("goals:dashboard.milestone.lean_hint"),
                    tip: t("goals:dashboard.milestone.lean_tip"),
                  },
                  {
                    key: "fi",
                    label: t("goals:dashboard.milestone.fi"),
                    value: targetAtGoalDisplay,
                    hint: t("goals:dashboard.milestone.fi_hint"),
                    tip: t("goals:dashboard.milestone.fi_tip"),
                  },
                  {
                    key: "fat",
                    label: t("goals:dashboard.milestone.fat_fire"),
                    value:
                      retirementOverview?.fatRequiredCapitalAtGoalAge == null
                        ? null
                        : chartValueMode === "nominal"
                          ? retirementOverview.fatRequiredCapitalAtGoalAge
                          : retirementOverview.fatRequiredCapitalAtGoalAge / inflationFactorToGoal,
                    hint: t("goals:dashboard.milestone.fat_hint"),
                    tip: t("goals:dashboard.milestone.fat_tip"),
                  },
                ].map((m) => {
                  const portfolio = m.portfolio ?? milestonePortfolioDisplay;
                  const pct =
                    m.value == null ? 0 : m.value === 0 ? 1 : Math.min(1, portfolio / m.value);
                  const reached = m.reached ?? (m.value != null && portfolio >= m.value);
                  return (
                    <div key={m.key} className="p-4">
                      <div className="mb-1.5 flex flex-wrap items-center gap-1.5">
                        <span className="text-muted-foreground text-2xs font-semibold tracking-wider uppercase">
                          {m.label}
                        </span>
                        <Tooltip>
                          <TooltipTrigger
                            render={
                              <button
                                type="button"
                                className="text-muted-foreground/70 hover:text-foreground inline-flex rounded-full transition-colors"
                                aria-label={t("goals:dashboard.milestone.more_info_about", {
                                  label: m.label,
                                })}
                              />
                            }
                          >
                            <Icons.Info className="h-3 w-3" />
                          </TooltipTrigger>
                          <TooltipContent className="max-w-xs text-xs">{m.tip}</TooltipContent>
                        </Tooltip>
                        {reached && (
                          <Badge
                            variant="default"
                            className="text-2xs bg-success hover:bg-success h-3.5 px-1.5 font-semibold tracking-wider"
                          >
                            {t("goals:dashboard.milestone.done")}
                          </Badge>
                        )}
                      </div>
                      <div className="text-lg font-semibold tracking-tight tabular-nums">
                        {m.value == null ? "—" : formatting.formatCompactAmount(m.value, currency)}
                      </div>
                      <div className="bg-muted/60 mt-2 h-[3px] overflow-hidden rounded-sm">
                        <div
                          className={`h-full transition-[width] duration-500 ${reached ? "bg-success" : "bg-success"}`}
                          style={{ width: `${pct * 100}%`, opacity: 0.85 }}
                        />
                      </div>
                      <div className="text-muted-foreground text-2xs mt-1.5">{m.hint}</div>
                    </div>
                  );
                })}
              </div>
            </Card>
          )}

          {/* Retirement spending coverage */}
          <Card>
            <CardHeader className="relative pb-4 sm:pe-56">
              <div className="min-w-0">
                <div className="mb-1 flex items-center gap-2">
                  <Icons.CreditCard className="text-muted-foreground h-3.5 w-3.5" />
                  <div className="text-muted-foreground text-2xs font-medium tracking-[0.15em] uppercase">
                    {t("goals:dashboard.coverage.kicker")}
                  </div>
                </div>
                <CardTitle className="text-lg leading-none font-semibold tracking-tight">
                  {L.budgetAt}
                </CardTitle>
                <div className="mt-2 flex items-start gap-1.5">
                  <p className="text-muted-foreground max-w-4xl text-sm leading-relaxed">
                    {coverageView === "at-retirement" ? (
                      <>
                        {t("goals:dashboard.coverage.snapshot_prefix", { age: coverageAge })}{" "}
                        <span className="text-foreground tabular-nums">
                          {t("goals:dashboard.coverage.amount_per_mo", {
                            amount: formatting.formatCompactAmount(
                              coverageSpendingMonthly,
                              currency,
                            ),
                          })}
                        </span>{" "}
                        {t("goals:dashboard.coverage.snapshot_suffix")}
                      </>
                    ) : (
                      <>{t("goals:dashboard.coverage.over_time_desc")}</>
                    )}
                  </p>
                  {coverageView === "over-time" && (
                    <Tooltip>
                      <TooltipTrigger
                        render={
                          <button
                            type="button"
                            className="text-muted-foreground hover:text-foreground mt-0.5 rounded-full transition-colors"
                            aria-label={t("goals:dashboard.coverage.chart_details_aria")}
                          />
                        }
                      >
                        <Icons.Info className="h-3.5 w-3.5" />
                      </TooltipTrigger>
                      <TooltipContent className="max-w-xs text-xs">
                        {t("goals:dashboard.coverage.over_time_tip", {
                          valueLabel: valueModeLabel,
                        })}
                      </TooltipContent>
                    </Tooltip>
                  )}
                </div>
              </div>
              <AnimatedToggleGroup<CoverageView>
                value={coverageView}
                onValueChange={setCoverageView}
                items={[
                  {
                    value: "at-retirement",
                    label: selectedYear
                      ? t("goals:dashboard.coverage.at_age", { age: coverageAge })
                      : t("goals:dashboard.coverage.at_retirement"),
                  },
                  { value: "over-time", label: t("goals:dashboard.coverage.over_time") },
                ]}
                size="xs"
                rounded="md"
                className="bg-muted/30 mt-4 w-fit border sm:absolute sm:end-5 sm:top-5 sm:mt-0"
              />
            </CardHeader>
            <CardContent className="space-y-3.5">
              {coverageView === "at-retirement" ? (
                <>
                  <div className="flex items-center justify-between gap-3">
                    <div className="text-foreground/90 text-sm">
                      {t("goals:dashboard.coverage.at_age_dash", { age: coverageAge })}{" "}
                      <span className="text-foreground font-semibold tabular-nums">
                        {t("goals:dashboard.coverage.amount_per_mo", {
                          amount: formatting.formatCompactAmount(coverageSpendingMonthly, currency),
                        })}
                      </span>{" "}
                      {t("goals:dashboard.coverage.planned_spending")}
                    </div>
                    {retirementYears.length > 1 && coverageYearIndex >= 0 && (
                      <div className="flex shrink-0 items-center gap-1">
                        <Button
                          variant="outline"
                          size="icon"
                          className="h-7 w-7"
                          aria-label={t("goals:dashboard.coverage.previous_year")}
                          disabled={coverageYearIndex === 0}
                          onClick={() =>
                            selectCoverageAge(retirementYears[coverageYearIndex - 1].age)
                          }
                        >
                          <Icons.ChevronLeft className="h-3.5 w-3.5 rtl:rotate-180" />
                        </Button>
                        <Button
                          variant="outline"
                          size="icon"
                          className="h-7 w-7"
                          aria-label={t("goals:dashboard.coverage.next_year")}
                          disabled={coverageYearIndex === retirementYears.length - 1}
                          onClick={() =>
                            selectCoverageAge(retirementYears[coverageYearIndex + 1].age)
                          }
                        >
                          <Icons.ChevronRight className="h-3.5 w-3.5 rtl:rotate-180" />
                        </Button>
                      </div>
                    )}
                  </div>

                  {/* Split bar — income streams + portfolio + shortfall */}
                  <div className="bg-muted/60 relative flex h-2.5 w-full overflow-hidden rounded-full border">
                    {budgetStreams.map((s, i) => {
                      const pct = Math.min(
                        100,
                        Math.max(0, coverageIncomeShare(s.monthlyAmount) * 100),
                      );
                      if (pct <= 0) return null;
                      return (
                        <div
                          key={s.streamId}
                          className="h-full transition-[width] duration-500"
                          style={{
                            width: `${pct}%`,
                            background: INCOME_STREAM_COLORS[i % INCOME_STREAM_COLORS.length],
                          }}
                          title={t("goals:dashboard.coverage.stream_title", {
                            label: s.label,
                            pct: numberFormatting.formatPercent(pct / 100, { digits: 0 }),
                          })}
                        />
                      );
                    })}
                    {coveragePortfolioPct > 0 && (
                      <div
                        className="bg-success h-full transition-[width] duration-500"
                        style={{ width: `${coveragePortfolioPct}%` }}
                        title={t("goals:dashboard.coverage.portfolio_withdrawal_title", {
                          pct: numberFormatting.formatPercent(coveragePortfolioPct / 100, {
                            digits: 0,
                          }),
                        })}
                      />
                    )}
                    {coverageShortfallPct > 0 && (
                      <div
                        className="bg-destructive/75 h-full transition-[width] duration-500"
                        style={{ width: `${coverageShortfallPct}%` }}
                        title={t("goals:dashboard.coverage.unfunded_title", {
                          pct: numberFormatting.formatPercent(coverageShortfallPct / 100, {
                            digits: 0,
                          }),
                        })}
                      />
                    )}
                  </div>
                  <div className="text-muted-foreground text-2xs flex flex-wrap items-center gap-x-3 gap-y-1">
                    {budgetStreams.length > 0 && (
                      <span className="flex items-center gap-1.5">
                        <span
                          className="inline-block h-2 w-2 rounded-sm"
                          style={{ background: COVERAGE_COLORS.income }}
                        />
                        {t("goals:dashboard.coverage.income_pct", {
                          pct: numberFormatting.formatPercent(coverageIncomePct / 100, {
                            digits: 0,
                          }),
                        })}
                      </span>
                    )}
                    {coveragePortfolioPct > 0 && (
                      <span className="flex items-center gap-1.5">
                        <span className="bg-success inline-block h-2 w-2 rounded-sm" />
                        {t("goals:dashboard.coverage.portfolio_pct", {
                          pct: numberFormatting.formatPercent(coveragePortfolioPct / 100, {
                            digits: 0,
                          }),
                        })}
                      </span>
                    )}
                    {coverageShortfallPct > 0 && (
                      <span className="flex items-center gap-1.5">
                        <span className="bg-destructive/75 inline-block h-2 w-2 rounded-sm" />
                        {t("goals:dashboard.coverage.unfunded_pct", {
                          pct: numberFormatting.formatPercent(coverageShortfallPct / 100, {
                            digits: 0,
                          }),
                        })}
                      </span>
                    )}
                    {budgetStreams.length === 0 && nextIncomeStartAge !== null && (
                      <span>
                        {t("goals:dashboard.coverage.no_income_active", {
                          age: coverageAge,
                          nextAge: nextIncomeStartAge,
                        })}
                      </span>
                    )}
                  </div>

                  <div className="grid gap-4 lg:grid-cols-2">
                    {/* Expense breakdown — no color dots */}
                    <div className="min-w-0">
                      <div className="text-muted-foreground text-2xs mb-1.5 font-semibold tracking-[0.14em] uppercase">
                        {t("goals:dashboard.coverage.spending_schedule")}
                      </div>
                      <div className="divide-border divide-y">
                        {coverageExpenseItems.map((r) => {
                          const isActive = isExpenseActiveAtAge(r, coverageAge);
                          const monthlyAmount = isActive
                            ? scaleForModeAtAge(
                                projectedAnnualExpenseNominalAtAge(
                                  { ...plan, expenses: { items: [r] } },
                                  coverageAge,
                                  calendar,
                                ) / 12,
                                coverageAge,
                              )
                            : r.monthlyAmount;
                          const status = coverageTimingLabel(
                            isActive,
                            r.startAge,
                            r.endAge,
                            coverageAge,
                            countsWhileSaving(r, calendar.firstAge),
                            t,
                            fireAgeForBudget,
                          );
                          return (
                            <div
                              key={r.id}
                              className="flex items-center justify-between gap-3 py-1.5 text-sm"
                            >
                              <span className="min-w-0">
                                <span className="text-foreground block truncate font-medium">
                                  {r.label}
                                </span>
                                <span className="text-muted-foreground text-2xs block truncate">
                                  {expenseAgeRangeLabel(r, plan.personal.planningHorizonAge)}
                                  {status ? ` · ${status}` : ""}
                                </span>
                              </span>
                              <span className="text-foreground shrink-0 tabular-nums">
                                {isOneTime(r)
                                  ? formatting.formatCompactAmount(monthlyAmount * 12, currency)
                                  : t("goals:dashboard.coverage.amount_per_mo", {
                                      amount: formatting.formatCompactAmount(
                                        monthlyAmount,
                                        currency,
                                      ),
                                    })}
                              </span>
                            </div>
                          );
                        })}
                      </div>
                    </div>

                    {/* Income schedule + current-age funding sources */}
                    <div className="min-w-0 border-t pt-3 lg:border-s lg:border-t-0 lg:ps-4 lg:pt-0">
                      <div className="text-muted-foreground text-2xs mb-1.5 font-semibold tracking-[0.14em] uppercase">
                        {t("goals:dashboard.coverage.income_schedule")}
                      </div>
                      <div className="space-y-1.5">
                        {coverageIncomeStreams.length === 0 && (
                          <div className="text-muted-foreground py-1 text-xs">
                            {t("goals:dashboard.coverage.no_income_configured")}
                          </div>
                        )}
                        {coverageIncomeStreams.map((s, i) => {
                          const isActive = isIncomeActiveAtAge(s, coverageAge);
                          const matchedBudgetStream = budgetStreams.find(
                            (stream) => stream.streamId === s.id,
                          );
                          const once = isOneTime({
                            startAge: s.startAge,
                            endAge: incomeEndAge(s),
                          });
                          const monthlyAmount =
                            isActive && matchedBudgetStream
                              ? scaleForModeAtAge(matchedBudgetStream.monthlyAmount, coverageAge)
                              : isActive && once
                                ? // Not part of the recurring budget: what the year's row lists for it.
                                  scaleForModeAtAge(
                                    (coverageSnapshot?.incomeByStream?.find(
                                      (payment) => payment.streamId === s.id,
                                    )?.amount ?? 0) / 12,
                                    coverageAge,
                                  )
                                : incomeStreamMonthlyAmount(plan, s, calendar);
                          const status = coverageTimingLabel(
                            isActive,
                            s.startAge,
                            incomeEndAge(s),
                            coverageAge,
                            countsWhileSaving({ ...s, endAge: incomeEndAge(s) }, calendar.firstAge),
                            t,
                            fireAgeForBudget,
                          );

                          return (
                            <div
                              key={s.id}
                              className="flex items-center justify-between gap-3 text-sm"
                            >
                              <span className="flex min-w-0 items-center gap-2">
                                <span
                                  className="inline-block h-2 w-2 shrink-0 rounded-sm"
                                  style={{
                                    background:
                                      INCOME_STREAM_COLORS[i % INCOME_STREAM_COLORS.length],
                                  }}
                                />
                                <span className="min-w-0">
                                  <span className="text-foreground block truncate font-medium">
                                    {s.label}
                                  </span>
                                  <span className="text-muted-foreground text-2xs block truncate">
                                    {incomeAgeRangeLabel(s, plan.personal.planningHorizonAge, t)}
                                    {status ? ` · ${status}` : ""}
                                  </span>
                                </span>
                              </span>
                              <span className="text-foreground shrink-0 tabular-nums">
                                {once
                                  ? formatting.formatCompactAmount(monthlyAmount * 12, currency)
                                  : t("goals:dashboard.coverage.amount_per_mo", {
                                      amount: formatting.formatCompactAmount(
                                        monthlyAmount,
                                        currency,
                                      ),
                                    })}{" "}
                                {isActive && matchedBudgetStream ? (
                                  <span className="text-muted-foreground text-2xs ms-1">
                                    {numberFormatting.formatPercent(
                                      coverageIncomeShare(matchedBudgetStream.monthlyAmount),
                                      { digits: 0 },
                                    )}
                                  </span>
                                ) : null}
                              </span>
                            </div>
                          );
                        })}
                        {(coveragePortfolioAppliedMonthly > 0 ||
                          coverageShortfallMonthly > 0 ||
                          coverageEstimatedTaxesMonthly > 0) && (
                          <div className="border-border mt-2 flex items-center justify-between gap-3 border-t pt-2">
                            <div className="text-muted-foreground text-2xs font-semibold tracking-[0.14em] uppercase">
                              {t("goals:dashboard.coverage.funding_at_age", {
                                age: coverageAge,
                              })}
                            </div>
                            {coveragePortfolioDrawRate != null && (
                              <Tooltip>
                                <TooltipTrigger
                                  render={
                                    <button
                                      type="button"
                                      className="text-muted-foreground hover:text-foreground text-2xs inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-medium transition-colors"
                                    />
                                  }
                                >
                                  {t("goals:dashboard.coverage.draw_on_portfolio")}{" "}
                                  <span className="text-foreground tabular-nums">
                                    {t("goals:dashboard.coverage.draw_rate_per_yr", {
                                      pct: numberFormatting.formatPercent(
                                        coveragePortfolioDrawRate,
                                        { digits: 1 },
                                      ),
                                    })}
                                  </span>
                                  <Icons.Info className="size-3" />
                                </TooltipTrigger>
                                <TooltipContent className="max-w-xs text-xs">
                                  {t("goals:dashboard.coverage.draw_rate_tip")}
                                </TooltipContent>
                              </Tooltip>
                            )}
                          </div>
                        )}
                        {coveragePortfolioAppliedMonthly > 0 && (
                          <div className="flex items-center justify-between gap-3 text-sm">
                            <span className="flex min-w-0 items-center gap-2">
                              <span className="bg-success inline-block h-2 w-2 shrink-0 rounded-sm" />
                              <span className="text-foreground truncate font-medium">
                                {t("goals:dashboard.coverage.portfolio_withdrawal")}
                              </span>
                            </span>
                            <span className="text-foreground shrink-0 tabular-nums">
                              {t("goals:dashboard.coverage.amount_per_mo", {
                                amount: formatting.formatCompactAmount(
                                  coveragePortfolioAppliedMonthly,
                                  currency,
                                ),
                              })}{" "}
                              <span className="text-muted-foreground text-2xs ms-1">
                                {numberFormatting.formatPercent(coveragePortfolioPct / 100, {
                                  digits: 0,
                                })}
                              </span>
                            </span>
                          </div>
                        )}
                        {coverageShortfallMonthly > 0 && (
                          <div className="flex items-center justify-between gap-3 text-sm">
                            <span className="flex min-w-0 items-center gap-2">
                              <span className="bg-destructive/75 inline-block h-2 w-2 shrink-0 rounded-sm" />
                              <span className="text-foreground truncate font-medium">
                                {t("goals:dashboard.coverage.unfunded_spending")}
                              </span>
                            </span>
                            <span className="text-foreground shrink-0 tabular-nums">
                              {t("goals:dashboard.coverage.amount_per_mo", {
                                amount: formatting.formatCompactAmount(
                                  coverageShortfallMonthly,
                                  currency,
                                ),
                              })}{" "}
                              <span className="text-muted-foreground text-2xs ms-1">
                                {numberFormatting.formatPercent(coverageShortfallPct / 100, {
                                  digits: 0,
                                })}
                              </span>
                            </span>
                          </div>
                        )}
                        {coverageEstimatedTaxesMonthly > 0 && (
                          <div className="text-muted-foreground text-2xs flex items-center justify-between gap-3 pt-1 italic">
                            <span>{t("goals:dashboard.coverage.withdrawal_taxes")}</span>
                            <span className="tabular-nums">
                              +
                              {t("goals:dashboard.coverage.amount_per_mo", {
                                amount: formatting.formatCompactAmount(
                                  coverageEstimatedTaxesMonthly,
                                  currency,
                                ),
                              })}
                            </span>
                          </div>
                        )}
                      </div>
                    </div>
                  </div>
                </>
              ) : coverageProjectionData.length > 1 ? (
                <div className="space-y-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="text-muted-foreground flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
                      <span className="flex items-center gap-1.5">
                        <span
                          className="inline-block h-2.5 w-2.5 rounded-sm"
                          style={{ background: COVERAGE_COLORS.income }}
                        />
                        {t("goals:dashboard.coverage.retirement_income")}
                      </span>
                      <span className="flex items-center gap-1.5">
                        <span
                          className="inline-block h-2.5 w-2.5 rounded-sm"
                          style={{ background: COVERAGE_COLORS.portfolio }}
                        />
                        {t("goals:dashboard.coverage.portfolio_withdrawal")}
                      </span>
                      {coverageProjectionData.some((pt) => pt.shortfall > 0) && (
                        <span className="flex items-center gap-1.5">
                          <span
                            className="inline-block h-2.5 w-2.5 rounded-sm"
                            style={{ background: COVERAGE_COLORS.shortfall }}
                          />
                          {t("goals:dashboard.coverage.unfunded")}
                        </span>
                      )}
                      <span className="flex items-center gap-1.5">
                        <span
                          className="block h-0 w-4 border-b border-dashed"
                          style={{ borderColor: COVERAGE_COLORS.planned }}
                        />
                        {t("goals:dashboard.coverage.planned_spending_legend")}
                      </span>
                    </div>
                    <span className="bg-muted/60 text-muted-foreground text-2xs rounded-full px-2.5 py-1 font-medium">
                      {t("goals:dashboard.coverage.showing", { valueLabel: valueModeLabel })}
                    </span>
                  </div>

                  <RetirementCoverageChart
                    data={coverageProjectionData}
                    ticks={coverageProjectionTicks}
                    currency={currency}
                    valueMode={chartValueMode}
                    fireAgeForBudget={fireAgeForBudget}
                    referenceLabelPrefix={L.prefix}
                    onSelectAge={(age) => {
                      // Only a retirement year has a settlement to show.
                      if (!retirementYears.some((pt) => pt.age === age)) return;
                      selectCoverageAge(age);
                      setCoverageView("at-retirement");
                    }}
                  />
                </div>
              ) : (
                <div className="text-muted-foreground rounded-md border border-dashed py-8 text-center text-sm">
                  {t("goals:dashboard.coverage.projection_unavailable")}
                </div>
              )}
            </CardContent>
          </Card>

          {/* Year-by-Year Snapshot — in main column with pagination */}
          <RetirementSnapshotTable
            snapshots={allSnapshots}
            hasPensionFunds={hasPensionFunds}
            incomeStartAges={incomeStartAges}
            fiAge={fiAge}
            phaseLabel={L.prefix}
            currency={currency}
            scaleForModeAtAge={scaleForModeAtAge}
          />

          <Card className="bg-muted/30 border-dashed">
            <CardContent className="text-muted-foreground flex gap-3 py-5 text-xs leading-relaxed">
              <Icons.Info className="mt-0.5 size-4 shrink-0" />
              <div className="space-y-1.5">
                <p className="text-foreground font-medium">
                  {t("goals:dashboard.disclaimer.title")}
                </p>
                <p>{t("goals:dashboard.disclaimer.body")}</p>
              </div>
            </CardContent>
          </Card>
        </div>

        {sidebar}
      </div>
    </div>
  );
}
