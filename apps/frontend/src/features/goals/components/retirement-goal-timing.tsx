import { useTranslation } from "react-i18next";
import { useRetirementOverview } from "../hooks/use-goal-detail";

/**
 * What a retirement goal shows where other goals show their deadline. The goal's
 * stored projected date is the plan's projected age turned into a date, and reads
 * as a deadline, so this shows the plan's ages instead, each with its label.
 */
export function RetirementGoalTiming({
  goalId,
  withDesiredAge = false,
}: {
  goalId: string;
  /** Add the age a FIRE plan asks for after the age it projects. */
  withDesiredAge?: boolean;
}) {
  const { t } = useTranslation();
  const { data: overview, isPending } = useRetirementOverview(goalId);

  // A goal with no plan yet has no ages to show.
  if (!overview) return <>{isPending ? "\u00a0" : t("goals:card.no_deadline")}</>;

  if (overview.analysisMode === "traditional") {
    return <>{t("goals:card.planned_retirement_at_age", { age: overview.desiredFireAge })}</>;
  }

  // The same age and the same "reached" rule as the planner's headline.
  const fiAge = overview.fiAge ?? overview.suggestedGoalAgeIfUnchanged;
  if (fiAge != null && overview.fiReached) return <>{t("goals:dashboard.badge.fi_reached")}</>;

  const projected =
    fiAge == null
      ? t("goals:card.fi_not_projected")
      : t("goals:card.projected_fi_at_age", { age: fiAge });
  if (!withDesiredAge) return <>{projected}</>;
  // Each half stays whole, so a narrow card breaks the line between them.
  return (
    <>
      <span className="whitespace-nowrap">{projected}</span> ·{" "}
      <span className="whitespace-nowrap">
        {t("goals:card.desired_age", { age: overview.desiredFireAge })}
      </span>
    </>
  );
}
