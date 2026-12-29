import { render } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { Goal, RetirementOverview } from "@/lib/types";
import { GoalCard } from "./goal-card";
import { RetirementGoalTiming } from "./retirement-goal-timing";

const overviewQuery = vi.hoisted(() => ({
  data: undefined as Partial<RetirementOverview> | undefined,
  isPending: false,
}));

vi.mock("../hooks/use-goal-detail", () => ({
  useRetirementOverview: () => overviewQuery,
}));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD", timezone: "UTC" } }),
}));

const fire: Partial<RetirementOverview> = {
  analysisMode: "fire",
  desiredFireAge: 65,
  fiAge: 54,
  suggestedGoalAgeIfUnchanged: null,
  fiReached: false,
};

function timingText(withDesiredAge = true) {
  const { container } = render(
    <RetirementGoalTiming goalId="goal-1" withDesiredAge={withDesiredAge} />,
  );
  return container.textContent;
}

describe("RetirementGoalTiming", () => {
  beforeEach(() => {
    overviewQuery.data = fire;
    overviewQuery.isPending = false;
  });

  it.each([
    {
      name: "FI before the desired age",
      overview: fire,
      text: "Projected FI at age 54 · desired age 65",
    },
    {
      name: "FI after the desired age",
      overview: { ...fire, fiAge: 70 },
      text: "Projected FI at age 70 · desired age 65",
    },
    {
      // The planner's headline falls back to this age too.
      name: "an age from savings alone",
      overview: { ...fire, fiAge: null, suggestedGoalAgeIfUnchanged: 72 },
      text: "Projected FI at age 72 · desired age 65",
    },
    {
      name: "FI never reached",
      overview: { ...fire, fiAge: null },
      text: "FI not projected · desired age 65",
    },
    { name: "FI already reached", overview: { ...fire, fiReached: true }, text: "FI reached" },
    {
      name: "a traditional plan",
      overview: { ...fire, analysisMode: "traditional", fiAge: null },
      text: "Planned retirement at age 65",
    },
  ])("labels $name", ({ overview, text }) => {
    overviewQuery.data = overview;
    expect(timingText()).toBe(text);
  });

  it("leaves the desired age out where there is no room for it", () => {
    expect(timingText(false)).toBe("Projected FI at age 54");
  });

  it("shows no ages for a goal with no plan", () => {
    overviewQuery.data = undefined;
    expect(timingText()).toBe("No deadline");
  });

  it("shows nothing while the plan loads", () => {
    overviewQuery.data = undefined;
    overviewQuery.isPending = true;
    expect(timingText()?.trim()).toBe("");
  });

  it("replaces the projected date on a retirement goal's card", () => {
    const goal: Goal = {
      id: "goal-1",
      goalType: "retirement",
      title: "Retirement",
      statusLifecycle: "active",
      statusHealth: "on_track",
      priority: 1,
      summaryCurrentValue: 250_000,
      summaryTargetAmount: 1_000_000,
      summaryProgress: 0.25,
      projectedCompletionDate: "2041-03-14",
      createdAt: "2026-08-18T00:00:00Z",
      updatedAt: "2026-08-18T00:00:00Z",
    };
    const { container } = render(
      <MemoryRouter>
        <GoalCard goal={goal} />
      </MemoryRouter>,
    );
    expect(container).toHaveTextContent("Projected FI at age 54 · desired age 65");
    expect(container).not.toHaveTextContent("2041");
    expect(container).not.toHaveTextContent(/\bleft\b/);
  });
});
