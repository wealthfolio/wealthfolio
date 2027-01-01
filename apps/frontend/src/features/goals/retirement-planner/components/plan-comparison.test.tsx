import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  RetirementComparison,
  RetirementOverview,
  RetirementTrajectoryPoint,
} from "@/lib/types";
import { BackendError } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { DEFAULT_RETIREMENT_PLAN } from "../lib/plan-adapter";
import type { RetirementPlan } from "../types";
import { PlanComparison } from "./plan-comparison";

const adapters = vi.hoisted(() => ({
  compareRetirementProposal: vi.fn(),
  applyRetirementProposal: vi.fn(),
  compareRetirementMarketRisk: vi.fn(),
  replayRetirementMarketPath: vi.fn(),
}));
vi.mock("@/adapters", () => adapters);
const privacy = vi.hoisted(() => ({ hidden: false, toggle: vi.fn() }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({
    isBalanceHidden: privacy.hidden,
    toggleBalanceVisibility: privacy.toggle,
  }),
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

/** The page as it stands, and `show` to give it a newer plan or overview. */
function renderPage(first: {
  plan?: RetirementPlan;
  planVersion?: number;
  overview?: RetirementOverview;
}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const page = (props: typeof first) => (
    <QueryClientProvider client={client}>
      <FormattingProvider locale="en-US">
        <TooltipProvider>
          <PlanComparison
            plan={props.plan ?? plan}
            planVersion={props.planVersion}
            plannerMode="traditional"
            goalId="goal"
            overview={props.overview ?? saved}
          />
        </TooltipProvider>
      </FormattingProvider>
    </QueryClientProvider>
  );
  const { rerender } = render(page(first));
  return { show: (next: typeof first) => rerender(page(next)) };
}
const renderComparison = (planVersion?: number) => renderPage({ planVersion });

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
    adapters.compareRetirementMarketRisk.mockReset();
    adapters.replayRetirementMarketPath.mockReset();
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

  it("asks once for a value dragged through others, and offers no apply until then", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(68, null)));
    renderComparison();

    setRetirementAge(66);
    setRetirementAge(67);
    setRetirementAge(68);
    expect(screen.getByRole("button", { name: "Review and apply" })).toBeDisabled();

    expect(await screen.findByText("The spending gap from age 75 is closed.")).toBeVisible();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeEnabled(),
    );
    expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(1);
    expect(adapters.compareRetirementProposal).toHaveBeenCalledWith("goal", { retirementAge: 68 });
  });

  it("keeps the latest proposal when an older answer arrives late", async () => {
    let answerFirst: (value: RetirementComparison) => void = () => undefined;
    adapters.compareRetirementProposal
      .mockImplementationOnce(() => new Promise((resolve) => (answerFirst = resolve)))
      .mockResolvedValueOnce(comparison(overview(68, null)));
    renderComparison();

    setRetirementAge(67);
    await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(1));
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
    await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(1));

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
    const renderQuoted = (plannerMode: "traditional" | "fire") =>
      render(
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <FormattingProvider locale="en-US">
            <TooltipProvider>
              <PlanComparison
                plan={plan}
                plannerMode={plannerMode}
                goalId="goal"
                overview={quoted}
              />
            </TooltipProvider>
          </FormattingProvider>
        </QueryClientProvider>,
      );
    // A FIRE plan can pay for every year and still retire later than wanted.
    renderQuoted("fire");
    expect(
      screen.getByText("Any one of these alone funds retiring at the age you want:"),
    ).toBeVisible();
    cleanup();

    renderQuoted("traditional");
    expect(screen.getByText("Any one of these alone pays for every year:")).toBeVisible();
    // Whole amounts, which is what the input shows.
    fireEvent.click(screen.getByRole("button", { name: "Save $413.00 more a month" }));
    await screen.findByText("The spending gap from age 75 is closed.");
    expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
      monthlyContribution: 1_413,
    });
    expect(screen.getByRole("textbox", { name: "Monthly contribution" })).toHaveValue("1,413");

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

  it("keeps only what was changed when the saved plan changes under an open proposal", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
    const { show } = renderPage({ planVersion: 3 });
    setRetirementAge(67);
    await screen.findByText("The first spending gap moves from age 75 to 78.");

    // Another device raised the contribution; the page reads the plan again.
    show({
      planVersion: 4,
      plan: { ...plan, investment: { ...plan.investment, monthlyContribution: 1_500 } },
    });
    await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(2));
    // The proposal is still the age alone: it does not put the old contribution back.
    expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
      retirementAge: 67,
    });
    expect(screen.getByRole("textbox", { name: "Monthly contribution" })).toHaveValue("1,500");
  });

  it("shows no saved amount in an input while balances are hidden", () => {
    privacy.hidden = true;
    try {
      renderComparison();
      expect(screen.getByRole("slider", { name: "Retirement age" })).toBeVisible();
      expect(screen.queryByRole("textbox", { name: "Monthly contribution" })).toBeNull();
      expect(screen.queryByRole("textbox", { name: "Recurring spending" })).toBeNull();
      expect(screen.queryByDisplayValue("1,000")).toBeNull();
      expect(screen.queryByDisplayValue("3,000")).toBeNull();
      fireEvent.click(screen.getByRole("button", { name: "Show Balance" }));
      expect(privacy.toggle).toHaveBeenCalledTimes(1);
    } finally {
      privacy.hidden = false;
    }
  });

  it("offers and reviews no change of an amount while balances are hidden", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(65, null)));
    const quoted = {
      ...saved,
      requiredCapitalReachable: true,
      suggestedGoalAgeIfUnchanged: 68,
      requiredAdditionalMonthlyContribution: 412.345,
      sustainableMonthlySpending: 2_700,
    } as RetirementOverview;
    try {
      const { show } = renderPage({ overview: quoted });
      fireEvent.click(screen.getByRole("button", { name: /^Save .* more a month$/ }));
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Review and apply" })).toBeEnabled(),
      );

      // Balances are hidden with a contribution change open: it cannot be read, so
      // it cannot be reviewed, and only the age is still offered.
      privacy.hidden = true;
      show({ overview: quoted });
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "Retire at 68" })).toBeVisible();
      expect(screen.queryByRole("button", { name: /more a month$/ })).toBeNull();
      expect(screen.queryByRole("button", { name: /^Spend / })).toBeNull();

      // Nor confirmed, when they are hidden with the review already open.
      privacy.hidden = false;
      show({ overview: quoted });
      fireEvent.click(screen.getByRole("button", { name: "Review and apply" }));
      const dialog = await screen.findByRole("alertdialog");
      privacy.hidden = true;
      show({ overview: quoted });
      expect(within(dialog).getByRole("button", { name: "Apply to plan" })).toBeDisabled();
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));
      expect(adapters.applyRetirementProposal).not.toHaveBeenCalled();
    } finally {
      privacy.hidden = false;
    }
  });

  it("caps a spending change at the limit of the plan as it is now", async () => {
    adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(65, 70)));
    const { show } = renderPage({ planVersion: 3 });
    const field = screen.getByRole("textbox", { name: "Recurring spending" });
    fireEvent.focus(field);
    fireEvent.change(field, { target: { value: "24000" } });
    fireEvent.blur(field);
    await waitFor(() =>
      expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
        recurringSpendingFactor: 8,
      }),
    );

    // Another device halves the saved spending: ten times that is now 15,000.
    show({
      planVersion: 4,
      plan: {
        ...plan,
        expenses: { items: [{ ...plan.expenses.items[0], monthlyAmount: 1_500 }] },
      },
    });
    await waitFor(() =>
      expect(adapters.compareRetirementProposal).toHaveBeenLastCalledWith("goal", {
        recurringSpendingFactor: 10,
      }),
    );
    expect(screen.getByRole("textbox", { name: "Recurring spending" })).toHaveValue("15,000");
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

    it("is not offered while the page shows another revision than the one compared", async () => {
      // The comparison below was worked out from revision 3.
      adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
      const invalidated = vi.spyOn(QueryClient.prototype, "invalidateQueries");
      renderComparison(2);
      setRetirementAge(67);
      await screen.findByText("The first spending gap moves from age 75 to 78.");
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeDisabled();
      // The page is told to read the stored plan again.
      expect(invalidated).toHaveBeenCalledWith({ queryKey: QueryKeys.goalPlan("goal") });
      invalidated.mockClear();
      cleanup();

      renderComparison(3);
      setRetirementAge(67);
      await screen.findByText("The first spending gap moves from age 75 to 78.");
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeEnabled();
      expect(invalidated).not.toHaveBeenCalled();
      invalidated.mockRestore();
    });

    it("cannot be confirmed once the comparison it lists is out of date", async () => {
      const dialog = await review();
      // A newer change is being worked out while the review is open.
      adapters.compareRetirementProposal.mockReturnValue(new Promise(() => {}));
      // The page behind an open dialog is hidden from assistive technology.
      fireEvent.change(screen.getByRole("slider", { name: "Retirement age", hidden: true }), {
        target: { value: "68" },
      });

      await waitFor(() =>
        expect(within(dialog).getByRole("button", { name: "Apply to plan" })).toBeDisabled(),
      );
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));
      expect(adapters.applyRetirementProposal).not.toHaveBeenCalled();
    });

    it("asks for another review when account values moved while the review was open", async () => {
      adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
      const { show } = renderPage({ planVersion: 3 });
      setRetirementAge(67);
      await screen.findByText("The first spending gap moves from age 75 to 78.");
      fireEvent.click(screen.getByRole("button", { name: "Review and apply" }));
      const dialog = await screen.findByRole("alertdialog");

      // Prices refresh: the page's overview and the comparison are worked out again.
      const repriced = { ...saved, portfolioNow: 410_000 } as RetirementOverview;
      adapters.compareRetirementProposal.mockResolvedValue({
        saved: repriced,
        proposal: overview(67, 79),
        planVersion: 3,
      });
      show({ planVersion: 3, overview: repriced });
      await waitFor(() => expect(adapters.compareRetirementProposal).toHaveBeenCalledTimes(2));
      await waitFor(() =>
        expect(within(dialog).getByRole("button", { name: "Apply to plan" })).toBeEnabled(),
      );
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));

      expect(await screen.findByRole("alert")).toHaveTextContent(
        "The plan or its account values changed since this comparison.",
      );
      expect(adapters.applyRetirementProposal).not.toHaveBeenCalled();
      // The proposal is still there, to review on the new values.
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("67");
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

    it("offers no apply on the refused comparison when working it out again fails", async () => {
      adapters.applyRetirementProposal.mockRejectedValue(new BackendError("GOAL_PLAN_CHANGED"));
      const dialog = await review();
      adapters.compareRetirementProposal.mockRejectedValue(new Error("offline"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Apply to plan" }));

      expect(
        await screen.findByText("The comparison could not be worked out. Try again."),
      ).toBeVisible();
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeDisabled();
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

  describe("the market test", () => {
    const summary = (paidInFull: number, unpaidPath: number | null) => ({
      paths: 5_000,
      onTime: 5_000,
      delayed: 0,
      neverStarted: 0,
      paidInFull,
      withUnpaid: 5_000 - paidInFull,
      typicalFirstUnpaidAge: unpaidPath === null ? null : 84,
      typicalUnpaidYears: unpaidPath === null ? null : 6,
      typicalUnpaidToday: unpaidPath === null ? null : 120_000,
      unpaidPath,
      closeToday: { p10: 0, p25: 0, p50: 250_000, p75: 0, p90: 0 },
    });
    const risk = {
      saved: summary(3_000, 12),
      proposal: summary(4_000, 41),
      gained: 1_000,
      lost: 0,
    };
    const year = (age: number, unpaidToday: number, annualReturn = -0.2) => ({
      age,
      retired: age >= 67,
      annualReturn,
      annualInflation: 0.02,
      openingToday: 100_000,
      plannedSpendingToday: 40_000,
      unpaidToday,
      closeToday: 80_000,
    });
    const proposed = async () => {
      adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(67, 78)));
      renderComparison();
      setRetirementAge(67);
      await screen.findByText("The first spending gap moves from age 75 to 78.");
    };
    const run = () => fireEvent.click(screen.getByRole("button", { name: "Run market test" }));

    it("is not offered without a proposal and runs only when asked", async () => {
      adapters.compareRetirementMarketRisk.mockResolvedValue(risk);
      renderComparison();
      expect(screen.queryByRole("button", { name: "Run market test" })).toBeNull();
      cleanup();

      await proposed();
      expect(adapters.compareRetirementMarketRisk).not.toHaveBeenCalled();
      run();

      const table = (await screen.findByText("Pays every bill")).closest("table")!;
      expect(adapters.compareRetirementMarketRisk).toHaveBeenCalledTimes(1);
      expect(adapters.compareRetirementMarketRisk).toHaveBeenCalledWith(
        "goal",
        { retirementAge: 67 },
        5_000,
      );
      expect(cells(table, "Pays every bill")).toEqual(["60.0%", "80.0%"]);
      expect(cells(table, "Has unfunded spending")).toEqual(["40.0%", "20.0%"]);
      expect(cells(table, "First year short, typically")).toEqual(["Age 84", "Age 84"]);
      expect(cells(table, "Unfunded spending, typically")).toEqual(["$120,000.00", "$120,000.00"]);
      // Every path retires on time here, so the three start rows say nothing.
      expect(within(table).queryByText("Retires later")).toBeNull();
      expect(
        screen.getByText(
          "On 1,000 of 5,000 paths the proposal pays every bill where the saved plan does not. On 0 it is the other way round.",
        ),
      ).toBeVisible();
    });

    it("drops the result when the proposal changes, until it is asked for again", async () => {
      adapters.compareRetirementMarketRisk.mockResolvedValue(risk);
      await proposed();
      run();
      await screen.findByText("Pays every bill");

      adapters.compareRetirementProposal.mockResolvedValue(comparison(overview(68, null)));
      setRetirementAge(68);

      await waitFor(() => expect(screen.queryByText("Pays every bill")).toBeNull());
      await screen.findByText("The spending gap from age 75 is closed.");
      expect(adapters.compareRetirementMarketRisk).toHaveBeenCalledTimes(1);
    });

    it("keeps the comparison and the proposal usable when the test fails", async () => {
      adapters.compareRetirementMarketRisk
        .mockRejectedValueOnce(new Error("worker died"))
        .mockResolvedValueOnce(risk);
      await proposed();
      run();

      expect(await screen.findByRole("alert")).toHaveTextContent(
        "The market test could not be run. The comparison above is not affected.",
      );
      expect(screen.getByText("The first spending gap moves from age 75 to 78.")).toBeVisible();
      expect(screen.getByRole("slider", { name: "Retirement age" })).toHaveValue("67");
      expect(screen.getByRole("button", { name: "Review and apply" })).toBeEnabled();
      // Failed once, and not run again on its own: not when the proposal is changed
      // and put back either.
      setRetirementAge(68);
      await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
      setRetirementAge(67);
      expect(await screen.findByRole("alert")).toBeVisible();
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Review and apply" })).toBeEnabled(),
      );
      expect(adapters.compareRetirementMarketRisk).toHaveBeenCalledTimes(1);

      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await screen.findByText("Pays every bill");
      expect(screen.queryByRole("alert")).toBeNull();
      expect(adapters.compareRetirementMarketRisk).toHaveBeenCalledTimes(2);
    });

    it("shows one path year by year, starting with a typical short one", async () => {
      adapters.compareRetirementMarketRisk.mockResolvedValue(risk);
      adapters.replayRetirementMarketPath.mockResolvedValue({
        saved: [year(66, 0), year(67, 20_000)],
        proposal: [year(66, 0), year(67, 0)],
      });
      await proposed();
      run();
      fireEvent.click(await screen.findByRole("button", { name: "See one path" }));

      const row = (await screen.findByRole("rowheader", { name: "67" })).closest("tr")!;
      expect(adapters.replayRetirementMarketPath).toHaveBeenCalledWith(
        "goal",
        { retirementAge: 67 },
        41,
      );
      // Paths are numbered from 1 on screen.
      expect(screen.getByRole("spinbutton", { name: "Path" })).toHaveValue(42);
      expect(
        within(row)
          .getAllByRole("cell")
          .map((cell) => cell.textContent),
      ).toEqual(["-20.0%", "$100,000.00", "$20,000.00", "$100,000.00", "—"]);
      const end = screen.getByRole("rowheader", { name: "Left at the end" }).closest("tr")!;
      expect(
        within(end)
          .getAllByRole("cell")
          .map((cell) => cell.textContent),
      ).toEqual(["$80,000.00", "$80,000.00"]);

      fireEvent.click(screen.getByRole("button", { name: "Next path" }));
      await waitFor(() =>
        expect(adapters.replayRetirementMarketPath).toHaveBeenLastCalledWith(
          "goal",
          { retirementAge: 67 },
          42,
        ),
      );
      // A path number can be typed from an empty field.
      const field = screen.getByRole("spinbutton", { name: "Path" });
      fireEvent.change(field, { target: { value: "" } });
      expect(field).toHaveValue(null);
      fireEvent.change(field, { target: { value: "7" } });
      expect(field).toHaveValue(7);
      await waitFor(() =>
        expect(adapters.replayRetirementMarketPath).toHaveBeenLastCalledWith(
          "goal",
          { retirementAge: 67 },
          6,
        ),
      );
      // Not a path: nothing is asked for, and leaving the field puts the path back.
      const asked = adapters.replayRetirementMarketPath.mock.calls.length;
      fireEvent.change(field, { target: { value: "9000" } });
      fireEvent.blur(field);
      expect(field).toHaveValue(7);
      expect(adapters.replayRetirementMarketPath).toHaveBeenCalledTimes(asked);

      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      expect(screen.queryByRole("spinbutton", { name: "Path" })).toBeNull();
    });

    it("gives each plan's return where the same market year treats them differently", async () => {
      adapters.compareRetirementMarketRisk.mockResolvedValue(risk);
      // At 66 the saved plan is retired and the proposal still saving.
      adapters.replayRetirementMarketPath.mockResolvedValue({
        saved: [year(66, 0, 0.038), year(67, 0)],
        proposal: [year(66, 0, 0.062), year(67, 0)],
      });
      await proposed();
      run();
      fireEvent.click(await screen.findByRole("button", { name: "See one path" }));

      const row = (await screen.findByRole("rowheader", { name: "66" })).closest("tr")!;
      expect(screen.getByRole("columnheader", { name: "Saved plan, return" })).toBeVisible();
      expect(screen.getByRole("columnheader", { name: "Proposal, return" })).toBeVisible();
      expect(
        within(row)
          .getAllByRole("cell")
          .map((cell) => cell.textContent),
      ).toEqual(["3.8%", "$100,000.00", "—", "6.2%", "$100,000.00", "—"]);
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
