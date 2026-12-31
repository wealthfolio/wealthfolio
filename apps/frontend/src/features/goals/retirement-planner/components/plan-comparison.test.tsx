import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  RetirementComparison,
  RetirementOverview,
  RetirementTrajectoryPoint,
} from "@/lib/types";
import { BackendError } from "@/lib/backend-error";
import { DEFAULT_RETIREMENT_PLAN } from "../lib/plan-adapter";
import type { RetirementPlan } from "../types";
import { PlanComparison } from "./plan-comparison";

const adapters = vi.hoisted(() => ({
  compareRetirementProposal: vi.fn(),
  applyRetirementProposal: vi.fn(),
}));
vi.mock("@/adapters", () => adapters);
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

const plan: RetirementPlan = {
  ...DEFAULT_RETIREMENT_PLAN,
  personal: {
    ...DEFAULT_RETIREMENT_PLAN.personal,
    currentAge: 64,
    targetRetirementAge: 65,
    planningHorizonAge: 80,
  },
  investment: {
    ...DEFAULT_RETIREMENT_PLAN.investment,
    monthlyContribution: 1_000,
    inflationRate: 0,
  },
  expenses: {
    items: [
      { id: "living", label: "Living", monthlyAmount: 3_000 },
      { id: "roof", label: "Roof", monthlyAmount: 1_000, startAge: 66, endAge: 67 },
    ],
  },
  incomeStreams: [],
};

const year = (age: number, state: "working" | "covered" | "gap"): RetirementTrajectoryPoint => ({
  age,
  year: 2_000 + age,
  phase: state === "working" ? "accumulation" : "fire",
  portfolioStart: 0,
  annualContribution: 0,
  annualIncome: 0,
  annualExpenses: 36_000,
  plannedExpenses: state === "working" ? undefined : 36_000,
  fundedExpenses: state === "covered" ? 36_000 : state === "gap" ? 6_000 : undefined,
  annualShortfall: state === "gap" ? 30_000 : 0,
  netWithdrawalFromPortfolio: state === "covered" ? 36_000 : state === "gap" ? 6_000 : 0,
  portfolioEnd: 0,
  requiredCapital: null,
  pensionAssets: 0,
});
/** Ages 64 to 79: working until `retireAt`, short from `gapAt` on. */
const overview = (retireAt: number | null, gapAt: number | null) =>
  ({
    portfolioNow: 400_000,
    retirementStartAge: retireAt,
    taxBucketBalances: { taxable: 400_000, taxDeferred: 0, taxFree: 0 },
    trajectory: Array.from({ length: 16 }, (_, index) => {
      const age = 64 + index;
      if (retireAt === null || age < retireAt) return year(age, "working");
      return year(age, gapAt !== null && age >= gapAt ? "gap" : "covered");
    }),
  }) as unknown as RetirementOverview;

const saved = overview(65, 75);
const comparison = (proposal: RetirementOverview): RetirementComparison => ({
  saved,
  proposal,
  planVersion: 3,
});

function renderComparison() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <FormattingProvider locale="en-US">
        <TooltipProvider>
          <PlanComparison plan={plan} plannerMode="traditional" goalId="goal" overview={saved} />
        </TooltipProvider>
      </FormattingProvider>
    </QueryClientProvider>,
  );
}

const setRetirementAge = (age: number) =>
  fireEvent.change(screen.getByRole("slider", { name: "Retirement age" }), {
    target: { value: String(age) },
  });
const yearTable = () => screen.getByRole("table", { name: /in today's money/ });
const cells = (table: HTMLElement, rowName: string) =>
  within(within(table).getByRole("row", { name: new RegExp(`^${rowName}`) }))
    .getAllByRole("cell")
    .map((cell) => cell.textContent);

describe("PlanComparison", () => {
  beforeEach(() => {
    adapters.compareRetirementProposal.mockReset();
    adapters.applyRetirementProposal.mockReset();
  });

  it("shows the saved plan at its first gap, and asks nothing of the backend, until a value changes", () => {
    renderComparison();

    expect(adapters.compareRetirementProposal).not.toHaveBeenCalled();
    expect(
      screen.getByText("Change a value to compare a proposal with the saved plan."),
    ).toBeVisible();
    expect(screen.getByRole("table", { name: "Age 75, in today's money" })).toBeVisible();
    expect(cells(yearTable(), "Year")).toEqual(["Spending gap"]);
    expect(cells(yearTable(), "Planned spending")).toEqual(["$36,000.00"]);
    expect(cells(yearTable(), "Portfolio withdrawal")).toEqual(["$6,000.00"]);
    expect(cells(yearTable(), "Unfunded spending")).toEqual(["$30,000.00"]);
    const whole = screen.getByRole("table", { name: "Whole plan" });
    expect(cells(whole, "Retirement starts")).toEqual(["Age 65"]);
    expect(cells(whole, "Years with a gap")).toEqual(["5"]);
    expect(cells(whole, "Unfunded spending in all")).toEqual(["$150,000.00"]);
    expect(screen.getByRole("button", { name: "Discard" })).toBeDisabled();
  });

  it("sends only the changed value and shows both plans at the earliest gap", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
    renderComparison();

    setRetirementAge(67);

    expect(
      await screen.findByText("The first spending gap moves from age 75 to 78."),
    ).toBeVisible();
    expect(adapters.compareRetirementProposal).toHaveBeenCalledWith("goal", { retirementAge: 67 });
    expect(screen.getByText("Retirement starts at age 67 instead of 65.")).toBeVisible();
    expect(screen.getByRole("table", { name: "Age 75, in today's money" })).toBeVisible();
    expect(cells(yearTable(), "Year")).toEqual(["Spending gap", "Covered"]);
    expect(cells(yearTable(), "Unfunded spending")).toEqual(["$30,000.00", "$0.00"]);
    const whole = screen.getByRole("table", { name: "Whole plan" });
    expect(cells(whole, "First year with a gap")).toEqual(["Age 75", "Age 78"]);
    expect(cells(whole, "Years with a gap")).toEqual(["5", "2"]);
    // The roof bill at 66 now falls before retirement and was never confirmed.
    expect(
      screen.getByText("Left out of the proposal because they now fall before retirement: Roof."),
    ).toBeVisible();
  });

  it("moves the year shown with the keyboard-accessible slider", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
    renderComparison();
    setRetirementAge(67);
    await screen.findByText("The first spending gap moves from age 75 to 78.");

    fireEvent.change(screen.getByRole("slider", { name: "Year shown" }), {
      target: { value: "66" },
    });

    expect(screen.getByRole("table", { name: "Age 66, in today's money" })).toBeVisible();
    expect(cells(yearTable(), "Year")).toEqual(["Covered", "Working"]);
  });

  it("keeps the latest proposal when an older answer arrives late", async () => {
    let answerFirst: (value: RetirementComparison) => void = () => undefined;
    adapters.compareRetirementProposal
      .mockImplementationOnce(() => new Promise((resolve) => (answerFirst = resolve)))
      .mockResolvedValueOnce(comparison(overview(68, null)));
    renderComparison();

    setRetirementAge(67);
    setRetirementAge(68);
    expect(await screen.findByText("The spending gap from age 75 is closed.")).toBeVisible();

    answerFirst(comparison(overview(67, 78)));
    await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(2));
    expect(screen.getByText("The spending gap from age 75 is closed.")).toBeVisible();
    expect(screen.queryByText("The first spending gap moves from age 75 to 78.")).toBeNull();
  });

  it("discards the proposal, and an answer that arrives afterwards", async () => {
    let answer: (value: RetirementComparison) => void = () => undefined;
    adapters.compareRetirementProposal.mockImplementation(
      () => new Promise((resolve) => (answer = resolve)),
    );
    renderComparison();
    setRetirementAge(67);

    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    answer(comparison(overview(67, 78)));

    await waitFor(() =>
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("65"),
    );
    expect(
      screen.getByText("Change a value to compare a proposal with the saved plan."),
    ).toBeVisible();
    expect(screen.queryByText("The first spending gap moves from age 75 to 78.")).toBeNull();
    expect(cells(yearTable(), "Year")).toEqual(["Spending gap"]);
  });

  it("offers each quote of the saved plan as one change, checked by running it", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(65, null)));
    const quoted = {
      ...saved,
      requiredCapitalReachable: true,
      suggestedGoalAgeIfUnchanged: 68,
      requiredAdditionalMonthlyContribution: 412.345,
      sustainableMonthlySpending: 2_700,
    } as RetirementOverview;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <FormattingProvider locale="en-US">
          <TooltipProvider>
            <PlanComparison plan={plan} plannerMode="traditional" goalId="goal" overview={quoted} />
          </TooltipProvider>
        </FormattingProvider>
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Save $412.35 more a month" }));
    await screen.findByText("The spending gap from age 75 is closed.");
    expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
      monthlyContribution: 1_412.35,
    });

    // A quote is one change from the saved plan, not one more on top of the last.
    fireEvent.click(screen.getByRole("button", { name: "Spend $2,700.00 a month" }));
    await waitFor(() =>
      expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
        recurringSpendingFactor: 0.9,
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Retire at 68" }));
    await waitFor(() =>
      expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
        retirementAge: 68,
      }),
    );
  });

  describe("applying a proposal", () => {
    const review = async () => {
      adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
      renderComparison();
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeDisabled();
      setRetirementAge(67);
      await screen.findByText("The first spending gap moves from age 75 to 78.");
      fireEvent.click(screen.getByRole("button", { name: "Review and apply" }));
      return screen.findByRole("alertdialog");
    };
    const reviewedRequest = {
      proposal: { retirementAge: 67 },
      planVersion: 3,
      portfolioNow: 400_000,
      taxBucketBalances: { taxable: 400_000, taxDeferred: 0, taxFree: 0 },
    };

    it("shows what changes, saves it once with what was reviewed, and drops the proposal", async () => {
      adapters.applyRetirementProposal.mockResolvedValue({});
      const dialog = await review();
      expect(cells(dialog, "Retirement age")).toEqual(["65", "67"]);
      expect(within(dialog).getAllByRole("row")).toHaveLength(2);
      // Nothing is saved before the review is confirmed.
      expect(adapters.applyRetirementProposal).not.toHaveBeenCalled();

      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));

      await waitFor(() =>
        expect(
          screen.getByText("Change a value to compare a proposal with the saved plan."),
        ).toBeVisible(),
      );
      expect(adapters.applyRetirementProposal).toHaveBeenCalledTimes(1);
      expect(adapters.applyRetirementProposal).toHaveBeenCalledWith("goal", reviewedRequest);
      expect(screen.getByRole("button", { name: "Discard" })).toBeDisabled();
    });

    it("cancelling the review saves nothing and keeps the proposal", async () => {
      const dialog = await review();
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));

      await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
      expect(adapters.applyRetirementProposal).not.toHaveBeenCalled();
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("67");
    });

    it("keeps the proposal and compares again when the plan changed under it", async () => {
      adapters.applyRetirementProposal.mockRejectedValue(new BackendError("GOAL_PLAN_CHANGED"));
      const dialog = await review();
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));

      expect(await screen.findByRole("alert")).toHaveTextContent(
        "The plan or its account values changed since this comparison.",
      );
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("67");
      await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(2));
      // Refused once, and not sent again on its own.
      expect(adapters.applyRetirementProposal).toHaveBeenCalledTimes(1);
    });

    it("keeps the proposal for another try when the save fails", async () => {
      adapters.applyRetirementProposal
        .mockRejectedValueOnce(new Error("disk full"))
        .mockResolvedValueOnce({});
      const dialog = await review();
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));

      expect(await screen.findByRole("alert")).toHaveTextContent("The change was not saved.");
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("67");
      expect(adapters.applyRetirementProposal).toHaveBeenCalledTimes(1);
      expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(1);

      fireEvent.click(screen.getByRole("button", { name: "Review and apply" }));
      fireEvent.click(
        within(await screen.findByRole("alertdialog")).getByRole("button", {
          name: "Apply to plan",
        }),
      );
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
      expect(adapters.applyRetirementProposal).toHaveBeenCalledTimes(2);
    });
  });

  it("says so when the comparison fails, and keeps the saved plan on screen", async () => {
    adapters.compareRetirementProposal.mockRejectedValue(new Error("no valuation"));
    renderComparison();

    setRetirementAge(67);

    expect(
      await screen.findByText("The comparison could not be worked out. Try again."),
    ).toBeVisible();
    expect(cells(yearTable(), "Year")).toEqual(["Spending gap"]);
  });

  it("says when the proposal never retires", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(null, null)));
    renderComparison();

    setRetirementAge(70);

    expect(await screen.findByText("With this proposal, retirement never starts.")).toBeVisible();
    const whole = screen.getByRole("table", { name: "Whole plan" });
    expect(cells(whole, "Retirement starts")).toEqual(["Age 65", "Never"]);
  });
});
