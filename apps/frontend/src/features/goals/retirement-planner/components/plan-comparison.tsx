import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  cn,
} from "@wealthfolio/ui";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { compareRetirementProposal } from "@/adapters";
import { GoalLeverRow as LeverRow, sliderMaxFor } from "@/features/goals/components/goal-lever-row";
import { useGoalPlanMutations } from "@/features/goals/hooks/use-goal-detail";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useDebouncedValue } from "@/hooks/use-debounced-value";
import { backendError } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import type {
  RetirementComparison,
  RetirementOverview,
  RetirementTrajectoryPoint,
} from "@/lib/types";
import { usePrivateAmountFormatting } from "../hooks/use-private-amount-formatting";
import { boundedInflationFactor, rowAsFullYear, type PlannerMode } from "../lib/dashboard-math";
import { planCalendar, yearsUntilRow } from "../lib/plan-adapter";
import {
  comparedYearFigures,
  comparedYearState,
  comparisonHeadline,
  comparisonQuotes,
  MAX_SPENDING_FACTOR,
  comparisonStartAge,
  gapSummary,
  proposalFromLevers,
  savedLevers,
  uncountedOneTimeLabels,
  type ComparedYearState,
  type ComparisonLevers,
} from "../lib/plan-comparison";
import type { RetirementPlan } from "../types";
import { PlanComparisonRisk } from "./plan-comparison-risk";

interface Props {
  plan: RetirementPlan;
  /** The stored revision `plan` was read from. */
  planVersion?: number;
  plannerMode?: PlannerMode;
  goalId: string;
  overview?: RetirementOverview;
  /** Today in the user's time zone, as the rest of the page reads it. */
  today?: Date;
}

const STATE_CLASS: Record<ComparedYearState, string> = {
  working: "bg-muted-foreground/25",
  covered: "bg-success",
  gap: "bg-destructive",
};
// Unpaid years are striped as well as red, so the strip reads without colour.
const GAP_STRIPES =
  "repeating-linear-gradient(135deg, var(--bar-stripe) 0 4px, transparent 4px 8px)";

function YearStrip({
  label,
  rows,
  selectedAge,
  onSelect,
}: {
  label: string;
  rows: RetirementTrajectoryPoint[];
  selectedAge: number | undefined;
  onSelect: (age: number) => void;
}) {
  return (
    <div className="flex items-center gap-3">
      <div className="text-muted-foreground w-20 shrink-0 text-xs">{label}</div>
      <div className="flex h-6 min-w-0 flex-1 gap-px overflow-hidden rounded-sm">
        {rows.map((row) => {
          const state = comparedYearState(row);
          return (
            <div
              key={row.age}
              data-state={state}
              onClick={() => onSelect(row.age)}
              className={cn(
                "min-w-0 flex-1 cursor-pointer transition-opacity",
                STATE_CLASS[state],
                row.age !== selectedAge && "opacity-60",
              )}
              style={state === "gap" ? { backgroundImage: GAP_STRIPES } : undefined}
            />
          );
        })}
      </div>
    </div>
  );
}

/**
 * The saved plan beside one proposal that changes the retirement age, the monthly
 * saving and recurring spending. The backend works both out from the same plan
 * revision and account values. The proposal lives here only: nothing is saved.
 */
export function PlanComparison({ plan, planVersion, plannerMode, goalId, overview, today }: Props) {
  const calendar = planCalendar(plan.personal, today);
  const queryClient = useQueryClient();
  const { t } = useTranslation();
  const formatting = usePrivateAmountFormatting();
  const { isBalanceHidden, toggleBalanceVisibility } = useBalancePrivacy();
  const currency = plan.currency;
  const saved = savedLevers(plan);
  // Only the values that were changed. One left alone follows the saved plan, also
  // when that is changed elsewhere while a proposal is open.
  const [levers, setLevers] = useState<Partial<ComparisonLevers> | null>(null);
  // Counts the discards, so a result from before one is never shown again.
  const [draftId, setDraftId] = useState(0);
  const [pickedAge, setPickedAge] = useState<number | null>(null);
  // The comparison the open review dialog was opened on.
  const [reviewing, setReviewing] = useState<RetirementComparison | null>(null);
  // Why the last apply saved nothing. The proposal stays as it was either way.
  const [applyRefusal, setApplyRefusal] = useState<"plan_changed" | "apply_failed" | null>(null);
  const { applyProposalMutation } = useGoalPlanMutations(goalId);
  const current = { ...saved, ...levers };
  // The limit follows the saved plan, so the amount shown is the one compared and saved.
  current.monthlySpending = Math.min(
    current.monthlySpending,
    saved.monthlySpending * MAX_SPENDING_FACTOR,
  );
  const proposal = useMemo(
    () => (levers ? proposalFromLevers(plan, { ...savedLevers(plan), ...levers }) : {}),
    [levers, plan],
  );
  const hasChanges = Object.keys(proposal).length > 0;
  // What the comparison is asked for: the proposal once the levers have rested, so a
  // drag asks once.
  const asked = useDebouncedValue(proposal, 250);
  const settled = asked === proposal;
  // An amount that cannot be read is not offered, or reviewed, while balances are hidden.
  const quotes = comparisonQuotes(plan, overview).filter(
    (quote) => !isBalanceHidden || quote.kind === "retire_at",
  );
  const hiddenAmountChange =
    isBalanceHidden && ("monthlyContribution" in proposal || "recurringSpendingFactor" in proposal);
  const planKey = useMemo(() => JSON.stringify(plan), [plan]);

  const comparison = useQuery({
    queryKey: [
      QueryKeys.RETIREMENT_COMPARISON,
      draftId,
      goalId,
      plannerMode,
      planKey,
      planVersion,
      overview?.portfolioNow,
      overview?.taxBucketBalances,
      asked,
    ],
    queryFn: async () => {
      const compared = await compareRetirementProposal(goalId, asked);
      // The backend compared a newer plan than the one on this page: read it again,
      // and the overview the quotes come from.
      if (planVersion !== undefined && compared.planVersion !== planVersion) {
        void queryClient.invalidateQueries({ queryKey: QueryKeys.goalPlan(goalId) });
        void queryClient.invalidateQueries({ queryKey: QueryKeys.retirementOverview(goalId) });
      }
      return compared;
    },
    enabled: hasChanges && settled,
    // While a newer change is worked out, the last result of the same draft stays up.
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[1] === draftId ? previous : undefined,
  });
  const result = hasChanges ? comparison.data : undefined;

  const savedOverview = result?.saved ?? overview;
  const savedRows = savedOverview?.trajectory ?? [];
  const proposalRows = result?.proposal.trajectory;
  const startAge = comparisonStartAge(savedRows, proposalRows ?? savedRows);
  const firstAge = savedRows[0]?.age;
  const lastAge = savedRows[savedRows.length - 1]?.age;
  const selectedAge =
    pickedAge !== null && firstAge !== undefined && pickedAge >= firstAge && pickedAge <= lastAge!
      ? pickedAge
      : startAge;

  const toTodayValue = (value: number, age: number) =>
    value / boundedInflationFactor(plan.investment.inflationRate, yearsUntilRow(calendar, age));
  const money = (value: number) => formatting.formatAmount(value, currency);
  const ageLabel = (age: number | null | undefined, none: string) =>
    age == null ? none : t("goals:dashboard.age_label", { age });

  const changeLevers = (next: Partial<ComparisonLevers>) => {
    setApplyRefusal(null);
    setLevers(
      Object.fromEntries(
        Object.entries(next).filter(
          ([key, value]) => value !== saved[key as keyof ComparisonLevers],
        ),
      ),
    );
  };
  const setLever = (change: Partial<ComparisonLevers>) => changeLevers({ ...levers, ...change });
  const discard = () => {
    setApplyRefusal(null);
    setLevers(null);
    setPickedAge(null);
    setDraftId((id) => id + 1);
  };
  // Only a comparison that is on screen, up to date and worked out from the plan this
  // page shows can be applied: the inputs and the review list are read from that plan.
  const reviewed =
    result &&
    settled &&
    !comparison.isPlaceholderData &&
    !comparison.isFetching &&
    !comparison.isError &&
    (planVersion === undefined || result.planVersion === planVersion)
      ? result
      : undefined;
  const apply = () => {
    if (!reviewed || applyProposalMutation.isPending || hiddenAmountChange) return;
    // Worked out again while the review was open, on other account values: what was
    // reviewed is not what would be saved.
    if (reviewed !== reviewing) {
      setApplyRefusal("plan_changed");
      return;
    }
    setApplyRefusal(null);
    applyProposalMutation.mutate(
      {
        proposal,
        planVersion: reviewed.planVersion,
        portfolioNow: reviewed.saved.portfolioNow,
        taxBucketBalances: reviewed.saved.taxBucketBalances,
      },
      {
        onSuccess: discard,
        onError: (error) => {
          const changed = backendError(error)?.errorCode === "GOAL_PLAN_CHANGED";
          setApplyRefusal(changed ? "plan_changed" : "apply_failed");
          // Worked out again on what is stored now, for another review.
          if (changed) void comparison.refetch();
        },
      },
    );
  };
  const changes = [
    {
      key: "retirementAge",
      label:
        plannerMode === "fire"
          ? t("goals:sidebar.plan.desired_retirement_age")
          : t("goals:sidebar.plan.retirement_age"),
      from: String(saved.retirementAge),
      to: String(current.retirementAge),
    },
    {
      key: "monthlyContribution",
      label: t("goals:sidebar.plan.monthly_contribution"),
      from: money(saved.monthlyContribution),
      to: money(current.monthlyContribution),
    },
    {
      key: "recurringSpendingFactor",
      label: t("goals:comparison.recurring_spending"),
      from: money(saved.monthlySpending),
      to: money(current.monthlySpending),
    },
  ].filter((change) => change.key in proposal);

  const side = (sideOverview: RetirementOverview | undefined) => {
    const rows = sideOverview?.trajectory ?? [];
    const gaps = gapSummary(rows, toTodayValue);
    const row = rows.find((point) => point.age === selectedAge);
    return {
      retirementStartAge: sideOverview?.retirementStartAge,
      firstGapAge: gaps.firstAge,
      gaps,
      state: row ? comparedYearState(row) : undefined,
      // A year's amounts, and the first row can cover only what is left of this year.
      figures: row ? comparedYearFigures(rowAsFullYear(plan, row)) : undefined,
    };
  };
  const savedSide = side(savedOverview);
  const proposalSide = result ? side(result.proposal) : undefined;
  const headline = proposalSide ? comparisonHeadline(savedSide, proposalSide) : undefined;
  const retirementMoves =
    proposalSide?.retirementStartAge != null &&
    savedSide.retirementStartAge != null &&
    proposalSide.retirementStartAge !== savedSide.retirementStartAge
      ? { from: savedSide.retirementStartAge, to: proposalSide.retirementStartAge }
      : undefined;
  // What the proposal's later retirement leaves out that the saved plan counts.
  const newlyUncounted =
    result?.saved.retirementStartAge != null
      ? uncountedOneTimeLabels(
          plan,
          result.proposal.retirementStartAge ?? null,
          result.saved.retirementStartAge,
          today,
        )
      : [];

  const sides = [
    { key: "saved", label: t("goals:comparison.saved_plan"), data: savedSide },
    ...(proposalSide
      ? [{ key: "proposal", label: t("goals:comparison.proposal"), data: proposalSide }]
      : []),
  ];
  const yearRow = (
    label: string,
    pick: (figures: ReturnType<typeof comparedYearFigures>) => number,
  ) => (
    <tr className="border-border border-t">
      <th scope="row" className="py-1.5 text-start font-normal">
        {label}
      </th>
      {sides.map(({ key, data }) => (
        <td key={key} className="py-1.5 text-end tabular-nums">
          {data.figures && selectedAge !== undefined
            ? money(toTodayValue(pick(data.figures), selectedAge))
            : "—"}
        </td>
      ))}
    </tr>
  );
  const summaryRow = (label: string, value: (data: typeof savedSide) => string) => (
    <tr className="border-border border-t">
      <th scope="row" className="py-1.5 text-start font-normal">
        {label}
      </th>
      {sides.map(({ key, data }) => (
        <td key={key} className="py-1.5 text-end tabular-nums">
          {value(data)}
        </td>
      ))}
    </tr>
  );
  const columnHeads = (
    <tr>
      <th />
      {sides.map(({ key, label }) => (
        <th
          key={key}
          scope="col"
          className="text-muted-foreground w-28 pb-1.5 text-end font-normal sm:w-36"
        >
          {label}
        </th>
      ))}
    </tr>
  );

  return (
    <section>
      <div
        className={cn(
          cardSurfaceClassName,
          "grid gap-6 p-5 md:p-6 lg:grid-cols-[20rem_minmax(0,1fr)]",
        )}
      >
        {/* The card's header: it spans both columns and its line runs edge to edge. */}
        <div className="-mx-5 border-b px-5 pb-5 md:-mx-6 md:px-6 md:pb-6 lg:col-span-2">
          <p className="text-muted-foreground/60 text-2xs leading-none font-normal tracking-[0.24em] uppercase">
            {t("goals:comparison.eyebrow")}
          </p>
          <h2 className="mt-2 font-serif text-2xl leading-[1.05] font-normal tracking-[-0.02em]">
            {t("goals:comparison.heading")}
          </h2>
          <p className="text-muted-foreground mt-4 max-w-225 text-sm leading-relaxed">
            {t("goals:comparison.description")}
          </p>
        </div>
        <div>
          <LeverRow
            label={
              plannerMode === "fire"
                ? t("goals:sidebar.plan.desired_retirement_age")
                : t("goals:sidebar.plan.retirement_age")
            }
            value={current.retirementAge}
            onChange={(value) =>
              setLever({
                retirementAge: Math.min(Math.round(value), plan.personal.planningHorizonAge - 1),
              })
            }
            onReset={() => setLever({ retirementAge: saved.retirementAge })}
            canReset={current.retirementAge !== saved.retirementAge}
            min={calendar.firstAge}
            max={plan.personal.planningHorizonAge - 1}
            step={1}
            format={(value) => String(Math.round(value))}
          />
          {isBalanceHidden ? (
            // An input would show its amount. The two amounts come back with balances.
            <div className="space-y-2 py-4">
              {[
                t("goals:sidebar.plan.monthly_contribution"),
                ...(saved.monthlySpending > 0 ? [t("goals:comparison.recurring_spending")] : []),
              ].map((label) => (
                <div key={label} className="flex items-center justify-between gap-3 text-sm">
                  <span className="font-semibold">{label}</span>
                  <span className="text-muted-foreground">{money(0)}</span>
                </div>
              ))}
              <Button variant="outline" size="sm" onClick={toggleBalanceVisibility}>
                {t("common:component.show_balance")}
              </Button>
            </div>
          ) : (
            <>
              <LeverRow
                label={t("goals:sidebar.plan.monthly_contribution")}
                kind="money"
                value={current.monthlyContribution}
                onChange={(value) => setLever({ monthlyContribution: value })}
                onReset={() => setLever({ monthlyContribution: saved.monthlyContribution })}
                canReset={current.monthlyContribution !== saved.monthlyContribution}
                min={0}
                max={sliderMaxFor(
                  Math.max(current.monthlyContribution, saved.monthlyContribution),
                  20000,
                  5000,
                )}
                step={100}
                prefix={formatting.formatCurrencySymbol(currency)}
                format={(value) => String(Math.round(value))}
              />
              {saved.monthlySpending > 0 && (
                <LeverRow
                  label={t("goals:comparison.recurring_spending")}
                  hint={t("goals:comparison.recurring_spending_hint")}
                  kind="money"
                  value={current.monthlySpending}
                  onChange={(value) => setLever({ monthlySpending: value })}
                  onReset={() => setLever({ monthlySpending: saved.monthlySpending })}
                  canReset={current.monthlySpending !== saved.monthlySpending}
                  min={0}
                  inputMax={saved.monthlySpending * MAX_SPENDING_FACTOR}
                  // The hint beside it wraps; the amount keeps its width.
                  inputWidthClassName="w-36 shrink-0"
                  max={sliderMaxFor(
                    Math.max(current.monthlySpending, saved.monthlySpending * 2),
                    1000,
                    1000,
                  )}
                  step={50}
                  prefix={formatting.formatCurrencySymbol(currency)}
                  format={(value) => String(Math.round(value))}
                />
              )}
            </>
          )}
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              onClick={() => setReviewing(reviewed ?? null)}
              disabled={!reviewed || applyProposalMutation.isPending || hiddenAmountChange}
            >
              {applyProposalMutation.isPending
                ? t("goals:comparison.applying")
                : t("goals:comparison.review_apply")}
            </Button>
            <Button variant="outline" size="sm" onClick={discard} disabled={!levers}>
              {t("goals:comparison.discard")}
            </Button>
          </div>
          {applyRefusal && (
            <p
              role="alert"
              className="bg-warning-subtle text-warning-subtle-foreground mt-3 rounded-md px-2.5 py-1.5 text-xs leading-snug"
            >
              {t(`goals:comparison.${applyRefusal}`)}
            </p>
          )}
          {quotes.length > 0 && (
            <div className="mt-5 space-y-2">
              <p className="text-muted-foreground text-xs">
                {plannerMode === "fire"
                  ? t("goals:comparison.quotes_heading_fire")
                  : t("goals:comparison.quotes_heading")}
              </p>
              <div className="flex flex-wrap gap-2">
                {quotes.map((quote) => (
                  <Button
                    key={quote.kind}
                    variant="outline"
                    size="sm"
                    onClick={() => changeLevers(quote.levers)}
                  >
                    {quote.kind === "retire_at"
                      ? t("goals:comparison.quote.retire_at", { age: quote.value })
                      : t(`goals:comparison.quote.${quote.kind}`, { amount: money(quote.value) })}
                  </Button>
                ))}
              </div>
            </div>
          )}
        </div>

        <div className="min-w-0 space-y-4" aria-busy={comparison.isFetching || !settled}>
          {/* Empty until a value changes: it then takes no room above the year strip. */}
          <div aria-live="polite" className="empty:mb-0">
            {comparison.isError && hasChanges ? (
              <p className="text-destructive text-sm">{t("goals:comparison.error")}</p>
            ) : headline ? (
              <>
                <h3 className="text-lg leading-snug font-semibold">
                  {t(`goals:comparison.headline.${headline.key}`, headline.values)}
                </h3>
                {retirementMoves && (
                  <p className="text-muted-foreground mt-1 text-sm">
                    {t("goals:comparison.retirement_moves", retirementMoves)}
                  </p>
                )}
              </>
            ) : hasChanges ? (
              <p className="text-muted-foreground text-sm">
                {t("goals:risk_lab.actions.updating")}
              </p>
            ) : null}
          </div>

          {savedRows.length > 0 && selectedAge !== undefined && (
            <div
              className={cn(
                "space-y-4 transition-opacity",
                hasChanges && (comparison.isPlaceholderData || !settled) && "opacity-60",
              )}
            >
              <div className="space-y-1.5">
                <div aria-hidden="true" className="space-y-1.5">
                  <YearStrip
                    label={t("goals:comparison.saved_plan")}
                    rows={savedRows}
                    selectedAge={selectedAge}
                    onSelect={setPickedAge}
                  />
                  {proposalRows && (
                    <YearStrip
                      label={t("goals:comparison.proposal")}
                      rows={proposalRows}
                      selectedAge={selectedAge}
                      onSelect={setPickedAge}
                    />
                  )}
                </div>
                <div className="flex items-center gap-3">
                  <div className="w-20 shrink-0" />
                  <input
                    type="range"
                    aria-label={t("goals:comparison.year_shown")}
                    aria-valuetext={t("goals:dashboard.age_label", { age: selectedAge })}
                    value={selectedAge}
                    min={firstAge}
                    max={lastAge}
                    step={1}
                    onChange={(event) => setPickedAge(Number(event.target.value))}
                    className="lever-slider w-full min-w-0 flex-1"
                  />
                </div>
                <div className="text-muted-foreground text-2xs flex flex-wrap items-center gap-x-4 gap-y-1 ps-23">
                  {(["working", "covered", "gap"] as const).map((state) => (
                    <span key={state} className="flex items-center gap-1.5">
                      <span
                        className={cn("inline-block h-2.5 w-2.5 rounded-sm", STATE_CLASS[state])}
                        style={state === "gap" ? { backgroundImage: GAP_STRIPES } : undefined}
                      />
                      {t(`goals:comparison.state.${state}`)}
                    </span>
                  ))}
                </div>
              </div>

              <table className="w-full table-fixed text-sm">
                <caption className="text-foreground pb-1.5 text-start font-semibold">
                  {t("goals:comparison.year_heading", { age: selectedAge })}
                </caption>
                <thead>{columnHeads}</thead>
                <tbody>
                  <tr className="border-border border-t">
                    <th scope="row" className="py-1.5 text-start font-normal">
                      {t("goals:comparison.year_state")}
                    </th>
                    {sides.map(({ key, data }) => (
                      <td key={key} className="py-1.5 text-end">
                        {data.state ? t(`goals:comparison.state.${data.state}`) : "—"}
                      </td>
                    ))}
                  </tr>
                  {yearRow(
                    t("goals:dashboard.coverage.planned_spending_legend"),
                    (figures) => figures.budget,
                  )}
                  {yearRow(
                    t("goals:dashboard.coverage.retirement_income"),
                    (figures) => figures.incomeApplied,
                  )}
                  {yearRow(
                    t("goals:dashboard.coverage.portfolio_withdrawal"),
                    (figures) => figures.netWithdrawal,
                  )}
                  {yearRow(
                    t("goals:dashboard.coverage.unfunded_spending"),
                    (figures) => figures.unpaid,
                  )}
                </tbody>
              </table>

              <table className="w-full table-fixed text-sm">
                <caption className="text-foreground pb-1.5 text-start font-semibold">
                  {t("goals:comparison.whole_plan")}
                </caption>
                <thead>{columnHeads}</thead>
                <tbody>
                  {summaryRow(t("goals:comparison.retirement_starts"), (data) =>
                    ageLabel(data.retirementStartAge, t("goals:comparison.never")),
                  )}
                  {summaryRow(t("goals:comparison.first_gap_year"), (data) =>
                    ageLabel(data.firstGapAge, t("goals:comparison.none")),
                  )}
                  {summaryRow(t("goals:comparison.gap_years"), (data) => String(data.gaps.years))}
                  {summaryRow(t("goals:comparison.unfunded_total"), (data) =>
                    money(data.gaps.unpaidToday),
                  )}
                </tbody>
              </table>

              {newlyUncounted.length > 0 && (
                <p className="bg-warning-subtle text-warning-subtle-foreground rounded-md px-2.5 py-1.5 text-xs leading-snug">
                  {t("goals:comparison.uncounted", { items: newlyUncounted.join(", ") })}
                </p>
              )}
              {savedOverview && (
                <p className="text-muted-foreground text-xs">
                  {t("goals:comparison.basis", { amount: money(savedOverview.portfolioNow) })}
                </p>
              )}
              {hasChanges && (
                <PlanComparisonRisk
                  goalId={goalId}
                  proposal={proposal}
                  basisKey={JSON.stringify([
                    draftId,
                    plannerMode,
                    planKey,
                    overview?.portfolioNow,
                    overview?.taxBucketBalances,
                  ])}
                  ready={!!reviewed}
                  money={money}
                />
              )}
            </div>
          )}
        </div>
      </div>

      <AlertDialog
        open={reviewing !== null}
        onOpenChange={(open) => {
          if (!open) setReviewing(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("goals:comparison.review_title")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("goals:comparison.review_description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <table className="w-full text-sm">
            <thead>
              <tr>
                <th />
                <th scope="col" className="text-muted-foreground pb-1.5 text-end font-normal">
                  {t("goals:comparison.saved_plan")}
                </th>
                <th scope="col" className="text-muted-foreground pb-1.5 text-end font-normal">
                  {t("goals:comparison.proposal")}
                </th>
              </tr>
            </thead>
            <tbody>
              {changes.map((change) => (
                <tr key={change.key} className="border-border border-t">
                  <th scope="row" className="py-1.5 text-start font-normal">
                    {change.label}
                  </th>
                  <td className="py-1.5 text-end tabular-nums">{change.from}</td>
                  <td className="py-1.5 text-end font-semibold tabular-nums">{change.to}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {headline && (
            <p className="text-sm">
              {t(`goals:comparison.headline.${headline.key}`, headline.values)}
            </p>
          )}
          {newlyUncounted.length > 0 && (
            <p className="bg-warning-subtle text-warning-subtle-foreground rounded-md px-2.5 py-1.5 text-xs leading-snug">
              {t("goals:comparison.uncounted", { items: newlyUncounted.join(", ") })}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common:cancel")}</AlertDialogCancel>
            <AlertDialogAction onClick={apply} disabled={!reviewed || hiddenAmountChange}>
              {t("goals:comparison.apply")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
