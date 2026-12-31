import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { useSettingsContext } from "@/lib/settings-provider";
import { parseLocalDate } from "@/lib/utils";
import { getGoals } from "@/adapters";
import { DashboardCard } from "@/components/dashboard-card";
import {
  DashboardSectionLink,
  dashboardListClassName,
  dashboardRowClassName,
} from "@/components/dashboard-section";
import { RetirementGoalTiming } from "@/features/goals/components/retirement-goal-timing";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { QueryKeys } from "@/lib/query-keys";
import type { Goal } from "@/lib/types";
import { useQuery } from "@tanstack/react-query";
import { cn, useAmountFormatting, useNumberFormatting } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemSeparator,
} from "@wealthfolio/ui/components/ui/item";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import type { TFunction } from "i18next";
import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

const MAX_DISPLAYED_GOALS = 5;

function goalTime(goal: Goal) {
  const date = goal.targetDate ?? goal.projectedCompletionDate;
  if (!date) return Infinity;
  const time = new Date(date).getTime();
  return Number.isFinite(time) ? time : Infinity;
}

function goalTarget(goal: Goal) {
  return goal.summaryTargetAmount ?? goal.targetAmount ?? 0;
}

function sortDashboardGoals(a: Goal, b: Goal) {
  const aRetirement = a.goalType === "retirement" ? 0 : 1;
  const bRetirement = b.goalType === "retirement" ? 0 : 1;
  if (aRetirement !== bRetirement) return aRetirement - bRetirement;

  const dateDiff = goalTime(a) - goalTime(b);
  if (dateDiff !== 0) return dateDiff;

  const targetDiff = goalTarget(b) - goalTarget(a);
  if (targetDiff !== 0) return targetDiff;

  return new Date(a.createdAt).getTime() - new Date(b.createdAt).getTime();
}

function statusRingClass(status: Goal["statusHealth"]) {
  if (status === "off_track") return "stroke-destructive";
  if (status === "at_risk") return "stroke-warning";
  if (status === "on_track") return "stroke-success";
  return "stroke-muted-foreground/50";
}

/** The goal's progress as a ring in its status colour. `progress` is null when it isn't known. */
function GoalRing({ progress, status }: { progress: number | null; status: Goal["statusHealth"] }) {
  const numberFormatting = useNumberFormatting();
  const pct = Math.max(0, Math.min(1, progress ?? 0));
  const label = progress == null ? "–" : numberFormatting.formatPercent(pct, { digits: 0 });
  // Full and nothing to warn about. A goal without a deadline has no status, and a
  // fully funded retirement plan can still be at risk.
  const reached = pct === 1 && status !== "at_risk" && status !== "off_track";

  return (
    <div className="relative flex size-11 shrink-0 items-center justify-center">
      <svg viewBox="0 0 44 44" className="absolute inset-0 -rotate-90" aria-hidden="true">
        <circle
          cx="22"
          cy="22"
          r="20"
          fill="none"
          strokeWidth="3.5"
          className="stroke-foreground/10"
        />
        {pct > 0 && (
          <circle
            cx="22"
            cy="22"
            r="20"
            fill="none"
            strokeWidth="3.5"
            strokeLinecap="round"
            pathLength={100}
            strokeDasharray={`${pct * 100} 100`}
            className={reached ? "stroke-success" : statusRingClass(status)}
          />
        )}
      </svg>
      {reached ? (
        <>
          <Icons.Check className="text-success size-4" />
          <span className="sr-only">{label}</span>
        </>
      ) : (
        <span className="text-2xs font-semibold tabular-nums">{label}</span>
      )}
    </div>
  );
}

function formatTimeRemaining(t: TFunction, targetDate?: string, timezone?: string): string {
  if (!targetDate) return t("dashboard:goals.time_no_deadline");
  const target = parseLocalDate(targetDate);
  const now = parseLocalDate(formatZonedDateKey(new Date(), timezone));
  if (!Number.isFinite(target.getTime())) return t("dashboard:goals.time_no_deadline");
  if (target.getTime() <= now.getTime()) return t("dashboard:goals.time_due");
  let months =
    (target.getFullYear() - now.getFullYear()) * 12 + (target.getMonth() - now.getMonth());
  if (target.getDate() < now.getDate()) months -= 1;
  if (months < 0) months = 0;
  const years = Math.floor(months / 12);
  const remMonths = months % 12;
  if (years === 0) {
    return t("goals:card.months_left", { count: Math.max(1, remMonths) });
  }
  if (remMonths === 0) return t("goals:card.years_left", { count: years });
  return t("goals:card.years_months_left", { years, months: remMonths });
}

export function SavingGoals() {
  const { settings } = useSettingsContext();
  const amountFormatting = useAmountFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();

  const { data: goals, isLoading } = useQuery<Goal[], Error>({
    queryKey: [QueryKeys.GOALS],
    queryFn: getGoals,
  });

  if (isLoading) {
    return (
      <DashboardCard title={t("common:goals")} className={dashboardListClassName}>
        {[0, 1, 2].map((i) => (
          <Fragment key={i}>
            {i > 0 && <ItemSeparator />}
            <div className="flex items-center gap-3 py-3.5">
              <Skeleton className="size-11 shrink-0 rounded-full" />
              <div className="flex-1 space-y-2">
                <Skeleton className="h-4 w-1/2" />
                <Skeleton className="h-3 w-1/3" />
              </div>
              <Skeleton className="h-4 w-16" />
            </div>
          </Fragment>
        ))}
      </DashboardCard>
    );
  }

  const activeGoals = (goals ?? [])
    .filter((g) => g.statusLifecycle === "active")
    .sort(sortDashboardGoals);
  const visibleGoals = activeGoals.slice(0, MAX_DISPLAYED_GOALS);
  const hiddenGoalsCount = Math.max(0, activeGoals.length - visibleGoals.length);

  if (activeGoals.length === 0) {
    return (
      <DashboardCard
        title={t("common:goals")}
        action={<DashboardSectionLink to="/goals">{t("dashboard:view_all")}</DashboardSectionLink>}
      >
        <div className="py-2 text-center">
          <p className="text-sm">{t("dashboard:goals.no_goals_set")}</p>
          <Link
            to="/goals/new"
            className="text-muted-foreground hover:text-foreground mt-2 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
          >
            {t("dashboard:goals.create_first_goal")}
            <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" />
          </Link>
        </div>
      </DashboardCard>
    );
  }

  return (
    <DashboardCard
      title={t("common:goals")}
      className={dashboardListClassName}
      action={<DashboardSectionLink to="/goals">{t("dashboard:view_all")}</DashboardSectionLink>}
    >
      {visibleGoals.map((goal, index) => {
        const hasCurrentValue = goal.summaryCurrentValue != null;
        const currentValue = goal.summaryCurrentValue ?? 0;
        const target = goal.summaryTargetAmount ?? goal.targetAmount ?? 0;
        const currency = settings?.baseCurrency ?? goal.currency ?? "USD";
        const deadline = goal.targetDate ?? goal.projectedCompletionDate;
        const timeStr = formatTimeRemaining(t, deadline, settings?.timezone);
        const currentDisplay = isBalanceHidden
          ? "••••"
          : hasCurrentValue
            ? amountFormatting.formatCompactAmount(currentValue, currency)
            : "N/A";
        const targetDisplay = isBalanceHidden
          ? "••••"
          : target > 0
            ? amountFormatting.formatCompactAmount(target, currency)
            : "—";

        // An Item link: its padding and rounded corners carry the hover, and the negative
        // margin keeps the content on the card's padding.
        return (
          <Fragment key={goal.id}>
            {index > 0 && <ItemSeparator />}
            <Item
              size="sm"
              render={<Link to={`/goals/${goal.id}`} />}
              className={cn(dashboardRowClassName, "gap-3")}
            >
              <GoalRing
                progress={hasCurrentValue ? (goal.summaryProgress ?? null) : null}
                status={goal.statusHealth}
              />
              <ItemContent className="min-w-0 gap-1">
                <h3 className="truncate text-base leading-tight font-medium tracking-tight">
                  {goal.title}
                </h3>
                {/* The status is in words only when the goal needs attention. */}
                <ItemDescription className="line-clamp-none text-sm">
                  {goal.statusHealth === "off_track" && (
                    <>
                      <span className="text-destructive">{t("goals:card.off_track")}</span> ·{" "}
                    </>
                  )}
                  {goal.statusHealth === "at_risk" && (
                    <>
                      <span className="text-warning">{t("goals:card.at_risk")}</span> ·{" "}
                    </>
                  )}
                  <span>
                    {goal.goalType === "retirement" ? (
                      <RetirementGoalTiming goalId={goal.id} />
                    ) : (
                      timeStr
                    )}
                  </span>
                </ItemDescription>
              </ItemContent>
              <ItemActions className="shrink-0 flex-col items-end gap-1 text-end tabular-nums">
                <div className="text-base leading-tight font-semibold">{currentDisplay}</div>
                <div className="text-muted-foreground text-sm">
                  {t("dashboard:goals.of_target", { amount: targetDisplay })}
                </div>
              </ItemActions>
            </Item>
          </Fragment>
        );
      })}
      {hiddenGoalsCount > 0 && (
        <Link
          to="/goals"
          className="text-muted-foreground hover:text-foreground flex items-center justify-between pt-3 text-xs transition-colors"
        >
          <span>{t("dashboard:goals.more_goals", { count: hiddenGoalsCount })}</span>
          <Icons.ChevronRight className="h-4 w-4 rtl:rotate-180" />
        </Link>
      )}
    </DashboardCard>
  );
}

export default SavingGoals;
