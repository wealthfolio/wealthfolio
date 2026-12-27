import { fireEvent, render, screen, within } from "@testing-library/react";
import { createAmountFormatting, FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RetirementOverview } from "@/lib/types";
import { DEFAULT_RETIREMENT_PLAN, restOfYearFraction } from "../lib/plan-adapter";
import DashboardPage from "./dashboard-page";

vi.mock("../components/sidebar-configurator", () => ({
  SidebarConfigurator: () => <input aria-label="Draft spending" />,
}));
vi.mock("../components/retirement-snapshot-table", () => ({ RetirementSnapshotTable: () => null }));

const privacy = vi.hoisted(() => ({ hidden: false }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: privacy.hidden }),
}));

/** Rows are whole years from today on 1 January, which keeps the arithmetic simple. */
const NEW_YEARS_DAY = new Date(2026, 0, 1);

function renderOverview(
  lean: number | null,
  fat: number | null,
  overrides: Record<string, unknown> = {},
  plan = DEFAULT_RETIREMENT_PLAN,
  plannerMode: "fire" | "traditional" = "fire",
  today = NEW_YEARS_DAY,
) {
  const overview = {
    analysisMode: "fire",
    status: "on_track",
    successStatus: "on_track",
    fiAge: 50,
    retirementStartAge: 50,
    portfolioNow: 100_000,
    portfolioAtGoalAge: 400_000,
    netFireTarget: 500_000,
    requiredCapitalAtGoalAge: 400_000,
    requiredCapitalReachable: true,
    leanRequiredCapitalAtGoalAge: lean,
    fatRequiredCapitalAtGoalAge: fat,
    shortfallAtGoalAge: 0,
    surplusAtGoalAge: 0,
    coastAmountToday: 50_000,
    targetReconciliation: {
      inflationFactorToTarget: 2,
      requiredCapitalNominal: 400_000,
      requiredCapitalTodayValue: 200_000,
    },
    trajectory: [],
    ...overrides,
  } as unknown as RetirementOverview;
  render(
    <FormattingProvider locale="en-US">
      <TooltipProvider>
        <DashboardPage
          plan={plan}
          plannerMode={plannerMode}
          isLoading={false}
          today={today}
          portfolioData={{ totalValue: 100_000, holdings: [], isLoading: false, error: null }}
          retirementOverview={overview}
        />
      </TooltipProvider>
    </FormattingProvider>,
  );
}

it("preserves a draft while loading and refreshing, then resets it for a different goal", () => {
  const overview = {
    portfolioNow: 100_000,
    trajectory: [],
    status: "on_track",
    requiredCapitalAtGoalAge: 400_000,
    portfolioAtGoalAge: 400_000,
  } as unknown as RetirementOverview;
  const page = (goalId: string, result?: RetirementOverview, fetching = false) => (
    <FormattingProvider locale="en-US">
      <TooltipProvider>
        <DashboardPage
          goalId={goalId}
          plan={DEFAULT_RETIREMENT_PLAN}
          isLoading={!result}
          portfolioData={{ totalValue: 100_000, holdings: [], isLoading: false, error: null }}
          retirementOverview={result}
          retirementOverviewIsFetching={fetching}
        />
      </TooltipProvider>
    </FormattingProvider>
  );
  const draft = () => screen.getByLabelText("Draft spending");
  const { rerender } = render(page("first"));
  fireEvent.change(draft(), { target: { value: "2400" } });
  rerender(page("first", overview));
  expect(draft()).toHaveValue("2400");
  rerender(page("first", overview, true));
  fireEvent.change(draft(), { target: { value: "2500" } });
  rerender(page("first", { ...overview }));
  expect(draft()).toHaveValue("2500");
  rerender(page("second", overview));
  expect(draft()).toHaveValue("");
});

function renderWithGoalMilestones() {
  const trajectory = [34, 35, 36, 37].map((age) => ({
    age,
    year: 2026 + age - 34,
    phase: "accumulation",
    portfolioStart: 400_000 + (age - 34) * 40_000,
    portfolioEnd: 440_000 + (age - 34) * 40_000,
    requiredCapital: 800_000,
    netWithdrawalFromPortfolio: 0,
    annualContribution: 38_400,
    annualIncome: 0,
    annualExpenses: 0,
  }));
  const overview = {
    analysisMode: "fire",
    status: "on_track",
    successStatus: "on_track",
    fiAge: 50,
    retirementStartAge: 50,
    portfolioNow: 400_000,
    portfolioAtGoalAge: 400_000,
    requiredCapitalAtGoalAge: 800_000,
    requiredCapitalReachable: true,
    coastAmountToday: 50_000,
    trajectory,
  } as unknown as RetirementOverview;
  render(
    <FormattingProvider locale="en-US">
      <TooltipProvider>
        <DashboardPage
          plan={DEFAULT_RETIREMENT_PLAN}
          plannerMode="fire"
          isLoading={false}
          today={NEW_YEARS_DAY}
          portfolioData={{ totalValue: 400_000, holdings: [], isLoading: false, error: null }}
          retirementOverview={overview}
          goalMilestones={[
            {
              id: "home",
              title: "Home Down Payment",
              goalType: "home",
              targetAmount: 80_000,
              targetDate: "2029-01-23",
              statusHealth: "on_track",
              age: 36,
            },
          ]}
        />
      </TooltipProvider>
    </FormattingProvider>,
  );
}

function milestone(name: string) {
  return within(screen.getByText(name, { exact: true }).closest<HTMLElement>(".p-4")!);
}

describe("retirement spending milestones", () => {
  it("uses calculated scenario targets and converts their value basis", () => {
    const formatting = createAmountFormatting("en-US");
    renderOverview(120_000, 800_000);
    expect(
      milestone("Lean FIRE").getByText(formatting.formatCompactAmount(60_000, "USD")),
    ).toBeInTheDocument();
    expect(
      milestone("Fat FIRE").getByText(formatting.formatCompactAmount(400_000, "USD")),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByText("Nominal", { exact: true }));
    expect(
      milestone("Lean FIRE").getByText(formatting.formatCompactAmount(120_000, "USD")),
    ).toBeInTheDocument();
    expect(
      milestone("Fat FIRE").getByText(formatting.formatCompactAmount(800_000, "USD")),
    ).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(
      "You're projected to reach financial independence at age 50.",
    );
    expect(screen.getByRole("heading", { level: 1 })).not.toHaveTextContent("—");
  });

  it("distinguishes a valid zero target from an unavailable target", () => {
    renderOverview(0, null);
    expect(milestone("Lean FIRE").getByText("DONE")).toBeInTheDocument();
    expect(milestone("Fat FIRE").getByText("—")).toBeInTheDocument();
    expect(milestone("Fat FIRE").queryByText("DONE")).not.toBeInTheDocument();
  });
});

it("leaves today's amounts, progress and Coast FIRE alone in Nominal mode", () => {
  const formatting = createAmountFormatting("en-US");
  const coast = formatting.formatCompactAmount(150_000, "USD");
  // Prices double by the goal age. 100,000 today is short of the 150,000 Coast FIRE
  // amount, and is half of the 200,000 target in today's money.
  renderOverview(null, null, { coastAmountToday: 150_000, coastReached: false });

  const coastStaysPut = () => {
    expect(milestone("Coast FIRE").getByText(coast)).toBeInTheDocument();
    expect(milestone("Coast FIRE").queryByText("DONE")).not.toBeInTheDocument();
    expect(
      screen.getByText((_, element) => element?.textContent === `▲ Coast FIRE ${coast}`),
    ).toBeInTheDocument();
    expect(screen.getByTitle("Coast FIRE").getAttribute("style")).toContain("75%");
  };

  coastStaysPut();
  expect(screen.getByText("50.0% funded")).toBeInTheDocument();

  fireEvent.click(screen.getByText("Nominal", { exact: true }));
  coastStaysPut();
  expect(screen.getByText("50.0% funded in today's money")).toBeInTheDocument();
  expect(
    milestone("FI").getByText(formatting.formatCompactAmount(400_000, "USD")),
  ).toBeInTheDocument();
});

it("does not claim FIRE is reached when the plan never gets to retire", () => {
  renderOverview(null, null, {
    status: "off_track",
    successStatus: "shortfall",
    fiAge: null,
    retirementStartAge: null,
    netFireTarget: 90_000,
  });
  expect(screen.queryByText("FI reached")).not.toBeInTheDocument();
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("age 90");
});

it("shows each income stream's own amount, including funds with the same name", () => {
  const fund = {
    label: "Pension",
    streamType: "dc" as const,
    startAge: 45,
    adjustForInflation: false,
    currentValue: 120_000,
  };
  renderOverview(
    null,
    null,
    {
      budgetBreakdown: {
        totalMonthlyBudget: 4_000,
        monthlyPortfolioWithdrawal: 1_789,
        incomeStreams: [
          { streamId: "a", label: "Pension", monthlyAmount: 0, percentageOfBudget: 0 },
          { streamId: "b", label: "Pension", monthlyAmount: 2_200, percentageOfBudget: 0.55 },
        ],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      incomeStreams: [
        { ...fund, id: "a" },
        { ...fund, id: "b" },
      ],
    },
  );
  fireEvent.click(screen.getByText("Nominal"));
  const rows = screen
    .getAllByText("Pension")
    .map((name) => name.closest(".justify-between")!.textContent);
  expect(rows[0]).toContain("$0/mo");
  expect(rows[1]).toContain("$2.2K/mo");
});

it("shows the coverage rows in the same money as their total", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  const inflation = Math.pow(1.02, age - DEFAULT_RETIREMENT_PLAN.personal.currentAge);
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 1_000_000,
          portfolioEnd: 900_000,
          annualContribution: 0,
          annualIncome: 12_000 * inflation,
          annualExpenses: 48_000 * inflation,
          plannedExpenses: 48_000 * inflation,
          // Funded, short only by rounding.
          netWithdrawalFromPortfolio: 36_000 * inflation - 1e-9,
        },
      ],
      budgetBreakdown: {
        totalMonthlyBudget: 4_000 * inflation,
        monthlyPortfolioWithdrawal: 3_000 * inflation,
        incomeStreams: [
          {
            streamId: "a",
            label: "Pension",
            monthlyAmount: 1_000 * inflation,
            percentageOfBudget: 0.25,
          },
        ],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0.02 },
      expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 4_000 }] },
      incomeStreams: [
        {
          id: "a",
          label: "Pension",
          streamType: "db",
          startAge: age,
          adjustForInflation: true,
          monthlyAmount: 1_000,
        },
      ],
    },
  );
  const row = (name: string) => screen.getByText(name).closest(".justify-between")!.textContent;
  expect(row("Living")).toContain("$4K/mo");
  expect(row("Pension")).toContain("$1K/mo");
  expect(screen.queryByText(/Unfunded/)).not.toBeInTheDocument();

  fireEvent.click(screen.getByText("Nominal"));
  const nominal = (amount: number) => `$${((amount * inflation) / 1_000).toFixed(1)}K/mo`;
  expect(row("Living")).toContain(nominal(4_000));
  expect(row("Pension")).toContain(nominal(1_000));
});

it("lists a one-time amount on its own and keeps it out of the monthly budget", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      // The year itself pays the roof too.
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 1_000_000,
          portfolioEnd: 800_000,
          annualContribution: 0,
          annualIncome: 0,
          annualExpenses: 168_000,
          plannedExpenses: 168_000,
          netWithdrawalFromPortfolio: 168_000,
        },
      ],
      // The recurring budget, as the backend reports it.
      budgetBreakdown: {
        totalMonthlyBudget: 4_000,
        monthlyPortfolioWithdrawal: 4_000,
        incomeStreams: [],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0 },
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 4_000 },
          { id: "roof", label: "Roof", monthlyAmount: 10_000, startAge: age, endAge: age + 1 },
          { id: "car", label: "Car", monthlyAmount: 500, startAge: age - 5, endAge: age },
        ],
      },
      incomeStreams: [],
    },
  );
  const row = (name: string) => screen.getByText(name).closest(".justify-between")!.textContent;

  expect(screen.getByText(/^At age \d+ —/).textContent).toContain("$4K/mo");
  expect(row("Roof")).toContain("$120K");
  expect(row("Roof")).not.toContain("/mo");
  expect(row("Car")).toContain("Before retirement, not counted");
});

it.each([
  [
    "a retirement year that is short",
    { retirementStartAge: DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge, phase: "fire" },
  ],
  ["a FIRE plan that never retires", { retirementStartAge: null, phase: "accumulation" }],
])("keeps the gap visible when a one-time amount lands in %s", (_name, year) => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  renderOverview(
    null,
    null,
    {
      retirementStartAge: year.retirementStartAge,
      trajectory: [
        {
          age,
          year: 2046,
          phase: year.phase,
          portfolioStart: 10_000,
          portfolioEnd: 0,
          annualContribution: 0,
          annualIncome: 0,
          // A saving year carries no spending figures; the card reads the budget.
          annualExpenses: year.phase === "fire" ? 168_000 : 0,
          plannedExpenses: year.phase === "fire" ? 168_000 : undefined,
          netWithdrawalFromPortfolio: year.phase === "fire" ? 10_000 : 0,
          annualShortfall: year.phase === "fire" ? 158_000 : undefined,
        },
      ],
      // A year the card keeps whole comes with its one-time amounts in the budget.
      budgetBreakdown: {
        totalMonthlyBudget: 14_000,
        monthlyPortfolioWithdrawal: 14_000,
        incomeStreams: [],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0 },
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 4_000 },
          { id: "roof", label: "Roof", monthlyAmount: 10_000, startAge: age, endAge: age + 1 },
        ],
      },
      incomeStreams: [],
    },
  );

  expect(screen.getAllByText(/Unfunded/).length).toBeGreaterThan(0);
});

it("measures income against the spending shown when the card keeps a short year", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 10_000,
          portfolioEnd: 0,
          annualContribution: 0,
          annualIncome: 24_000,
          annualExpenses: 168_000,
          plannedExpenses: 168_000,
          netWithdrawalFromPortfolio: 10_000,
          annualShortfall: 134_000,
        },
      ],
      // Core measures the pension against the recurring budget: half of it.
      budgetBreakdown: {
        totalMonthlyBudget: 4_000,
        monthlyPortfolioWithdrawal: 2_000,
        incomeStreams: [
          { streamId: "a", label: "Pension", monthlyAmount: 2_000, percentageOfBudget: 0.5 },
        ],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0 },
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 4_000 },
          { id: "roof", label: "Roof", monthlyAmount: 10_000, startAge: age, endAge: age + 1 },
        ],
      },
      incomeStreams: [
        {
          id: "a",
          label: "Pension",
          streamType: "db",
          startAge: age,
          adjustForInflation: false,
          monthlyAmount: 2_000,
        },
      ],
    },
  );

  // 24,000 of the 168,000 the card shows for that year.
  expect(screen.getByText("Pension").closest(".justify-between")!.textContent).toContain("14%");
});

it("shows a one-time receipt in the same money as a one-time bill", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  // The year's row lists the receipt as core indexes it: 120,000 at 2% a year.
  const saleThatYear = 120_000 * 1.02 ** (age - DEFAULT_RETIREMENT_PLAN.personal.currentAge);
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 0,
          annualContribution: 0,
          annualIncome: saleThatYear,
          annualExpenses: 0,
          netWithdrawalFromPortfolio: 0,
          portfolioEnd: 0,
          requiredCapital: null,
          pensionAssets: 0,
          incomeByStream: [{ streamId: "sale", amount: saleThatYear }],
        },
      ],
      budgetBreakdown: {
        totalMonthlyBudget: 4_000,
        monthlyPortfolioWithdrawal: 4_000,
        incomeStreams: [],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0.02 },
      expenses: {
        items: [
          { id: "living", label: "Living", monthlyAmount: 4_000 },
          { id: "roof", label: "Roof", monthlyAmount: 10_000, startAge: age, endAge: age + 1 },
        ],
      },
      incomeStreams: [
        {
          id: "sale",
          label: "Sale",
          streamType: "db",
          startAge: age,
          endAge: age + 1,
          adjustForInflation: true,
          monthlyAmount: 10_000,
        },
      ],
    },
  );
  const amount = (name: string) =>
    /\$[\d.,]+K/.exec(screen.getByText(name).closest(".justify-between")!.textContent ?? "")?.[0];

  expect(amount("Sale")).toBe("$120K");
  fireEvent.click(screen.getByText("Nominal"));
  expect(amount("Sale")).not.toBe("$120K");
  expect(amount("Sale")).toBe(amount("Roof"));
});

it("takes financial independence from the backend, not from its own comparison", () => {
  // The fixture's portfolio is 100,000 against a retire-today target of 500,000.
  renderOverview(null, null, { status: "achieved", fiReached: true });
  expect(screen.getAllByText("FI reached").length).toBeGreaterThan(0);
});

it("does not claim financial independence the backend has not reported", () => {
  renderOverview(null, null, { netFireTarget: 50_000, fiReached: false });
  expect(screen.queryByText("FI reached")).not.toBeInTheDocument();
});

it("says a one-time bill goes unpaid before retirement, not that the goal is short by nothing", () => {
  const missed = { status: "at_risk", successStatus: "shortfall", savingShortfallAge: 61 };
  renderOverview(null, null, missed, DEFAULT_RETIREMENT_PLAN, "traditional");
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(
    "A one-time bill is projected to go unpaid at age 61 before retirement starts.",
  );
});

it("says so under the verdict of a plan waiting to be funded, which still gives its age", () => {
  renderOverview(null, null, { status: "at_risk", savingShortfallAge: 61 });
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(
    /financial independence at age 50/,
  );
  expect(
    screen.getByText(/A one-time bill at age 61 is projected to go unpaid before retirement/),
  ).toBeInTheDocument();
  // On time, so not "0 yrs late".
  expect(screen.getByText("At risk")).toBeInTheDocument();
  expect(screen.queryByText(/yrs? late/)).toBeNull();
});

it("still says so when financial independence is already reached", () => {
  // Income covers the spending, so nothing is needed to retire today, and nothing is
  // held to pay the bill either.
  renderOverview(null, null, { status: "at_risk", fiReached: true, savingShortfallAge: 61 });
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(/financial independence/);
  expect(
    screen.getByText(/A one-time bill at age 61 is projected to go unpaid before retirement/),
  ).toBeInTheDocument();
});

it("keeps the goal-age shortfall as the verdict when both are reported", () => {
  renderOverview(
    null,
    null,
    {
      status: "at_risk",
      successStatus: "shortfall",
      savingShortfallAge: 61,
      shortfallAtGoalAge: 50_000,
    },
    DEFAULT_RETIREMENT_PLAN,
    "traditional",
  );
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(
    /your projected shortfall is/,
  );
});

it("shows what the engine reports unpaid in both value modes", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  const inflation = Math.pow(1.02, age - DEFAULT_RETIREMENT_PLAN.personal.currentAge);
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 36_000 * inflation - 1.2,
          portfolioEnd: 0,
          annualContribution: 0,
          annualIncome: 12_000 * inflation,
          annualExpenses: 48_000 * inflation,
          plannedExpenses: 48_000 * inflation,
          netWithdrawalFromPortfolio: 36_000 * inflation - 1.2,
          // Under a dollar in today's money, over a dollar in the year's own.
          annualShortfall: 1.2,
        },
      ],
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0.02 },
    },
  );
  expect(screen.getAllByText(/Unfunded/).length).toBeGreaterThan(0);

  fireEvent.click(screen.getByText("Nominal"));
  expect(screen.getAllByText(/Unfunded/).length).toBeGreaterThan(0);
});

describe("savings goal milestones on the trajectory chart", () => {
  it("lets the legend entry show and hide them", () => {
    renderWithGoalMilestones();
    const toggle = screen.getByRole("button", { name: "Savings goals" });
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "true");
  });
});

describe("hidden balances", () => {
  afterEach(() => {
    privacy.hidden = false;
  });

  it("masks every amount and keeps the ages", () => {
    privacy.hidden = true;
    renderOverview(120_000, 800_000);
    expect(milestone("Lean FIRE").getByText("••••")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/\$\s?\d/);
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("age 50");
  });
});

it("shows the unfunded bill at the desired age when FIRE never starts", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  // Accumulation points omit plannedExpenses and annualShortfall. The recurring
  // budget starts the next year, so only the one-time bill is due at this age, and
  // the budget of a plan that never retires keeps it.
  renderOverview(
    null,
    null,
    {
      retirementStartAge: null,
      fiAge: null,
      portfolioNow: 0,
      status: "off_track",
      trajectory: [
        {
          age,
          year: 2046,
          phase: "accumulation",
          portfolioStart: 0,
          portfolioEnd: 0,
          annualContribution: 0,
          annualIncome: 0,
          annualExpenses: 0,
          netWithdrawalFromPortfolio: 0,
        },
      ],
      budgetBreakdown: {
        totalMonthlyBudget: 10_000,
        monthlyPortfolioWithdrawal: 10_000,
        incomeStreams: [],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: {
        ...DEFAULT_RETIREMENT_PLAN.investment,
        inflationRate: 0,
        monthlyContribution: 0,
      },
      expenses: {
        items: [
          { id: "roof", label: "Roof", monthlyAmount: 10000, startAge: age, endAge: age + 1 },
          { id: "living", label: "Living", startAge: age + 1, monthlyAmount: 1000 },
        ],
      },
      incomeStreams: [],
    },
  );
  expect(screen.queryByText("Unfunded 100%")).toBeVisible();
});

it("includes one-time income in the funding legend for a short year", () => {
  const age = DEFAULT_RETIREMENT_PLAN.personal.targetRetirementAge;
  renderOverview(
    null,
    null,
    {
      analysisMode: "traditional",
      retirementStartAge: age,
      portfolioNow: 0,
      trajectory: [
        {
          age,
          year: 2046,
          phase: "fire",
          portfolioStart: 0,
          portfolioEnd: 0,
          annualContribution: 0,
          annualIncome: 12000,
          annualExpenses: 24000,
          plannedExpenses: 24000,
          annualShortfall: 12000,
          netWithdrawalFromPortfolio: 0,
        },
      ],
      // A short year is kept whole, so its budget lists the one-time receipt.
      budgetBreakdown: {
        totalMonthlyBudget: 2000,
        monthlyPortfolioWithdrawal: 1000,
        incomeStreams: [{ streamId: "gift", label: "Gift", monthlyAmount: 1000 }],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      investment: {
        ...DEFAULT_RETIREMENT_PLAN.investment,
        inflationRate: 0,
        monthlyContribution: 0,
      },
      expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 2000 }] },
      incomeStreams: [
        {
          id: "gift",
          label: "Gift",
          streamType: "db",
          monthlyAmount: 1000,
          startAge: age,
          endAge: age + 1,
          adjustForInflation: false,
        },
      ],
    },
  );
  expect(screen.queryByText("Unfunded 50%")).toBeVisible();
  expect(screen.queryByText("Income 50%")).toBeVisible();
});

it("shows a retirement that starts this year at a full year's rates", () => {
  // Retiring now, on 1 July: the first row is only the rest of the year.
  const midYear = new Date(2026, 6, 1);
  const f = restOfYearFraction(midYear);
  const age = DEFAULT_RETIREMENT_PLAN.personal.currentAge;
  renderOverview(
    null,
    null,
    {
      retirementStartAge: age,
      trajectory: [
        {
          age,
          year: 2026,
          yearFraction: f,
          phase: "fire",
          portfolioStart: 1_000_000,
          portfolioEnd: 990_000,
          annualContribution: 0,
          annualIncome: 12_000 * f,
          annualExpenses: 48_000 * f,
          plannedExpenses: 48_000 * f,
          netWithdrawalFromPortfolio: 36_000 * f,
          grossWithdrawal: 36_000 * f,
          annualTaxes: 0,
          annualShortfall: 0,
        },
      ],
      budgetBreakdown: {
        totalMonthlyBudget: 4_000,
        monthlyPortfolioWithdrawal: 3_000,
        incomeStreams: [
          { streamId: "a", label: "Pension", monthlyAmount: 1_000, percentageOfBudget: 0.25 },
        ],
      },
    },
    {
      ...DEFAULT_RETIREMENT_PLAN,
      personal: { ...DEFAULT_RETIREMENT_PLAN.personal, targetRetirementAge: age },
      expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 4_000 }] },
      incomeStreams: [
        {
          id: "a",
          label: "Pension",
          streamType: "db",
          startAge: age,
          adjustForInflation: true,
          monthlyAmount: 1_000,
        },
      ],
    },
    "fire",
    midYear,
  );
  const atAge = screen.getByText(new RegExp(`^At age ${age} —`)).textContent;
  expect(atAge).toContain("$4K/mo");
  expect(screen.getByText(/Income 25%/)).toBeInTheDocument();
  expect(screen.queryByText(/Unfunded/)).not.toBeInTheDocument();
});

it("treats zero counted shares as a valid projection", () => {
  renderOverview(null, null, { portfolioNow: 0 });
  expect(screen.getByText("Counted today")).toBeVisible();
  expect(screen.queryByText(/No portfolio data found/)).toBeNull();
});

describe("the year the coverage card shows", () => {
  const year = (age: number, extra: Record<string, unknown> = {}) => ({
    age,
    year: 2_000 + age,
    phase: "fire",
    portfolioStart: 100_000,
    portfolioEnd: 88_000,
    annualContribution: 0,
    annualIncome: 0,
    annualExpenses: 12_000,
    plannedExpenses: 12_000,
    fundedExpenses: 12_000,
    annualShortfall: 0,
    netWithdrawalFromPortfolio: 12_000,
    grossWithdrawal: 12_000,
    annualTaxes: 0,
    requiredCapital: null,
    pensionAssets: 0,
    ...extra,
  });
  const plan = {
    ...DEFAULT_RETIREMENT_PLAN,
    personal: {
      ...DEFAULT_RETIREMENT_PLAN.personal,
      currentAge: 60,
      targetRetirementAge: 65,
      planningHorizonAge: 67,
    },
    investment: { ...DEFAULT_RETIREMENT_PLAN.investment, inflationRate: 0 },
    expenses: { items: [{ id: "living", label: "Living", monthlyAmount: 1_000 }] },
    incomeStreams: [
      {
        id: "pension",
        label: "Pension",
        streamType: "db" as const,
        startAge: 66,
        adjustForInflation: false,
        monthlyAmount: 500,
      },
    ],
  };
  const overview = {
    retirementStartAge: 65,
    trajectory: [
      { ...year(64), phase: "accumulation" },
      year(65),
      // Core's own settlement of the year: the pension pays half, the portfolio a third,
      // a sixth goes unpaid, and the withdrawal is taxed at nothing.
      year(66, {
        annualIncome: 6_000,
        netWithdrawalFromPortfolio: 4_000,
        grossWithdrawal: 4_000,
        fundedExpenses: 10_000,
        annualShortfall: 2_000,
        incomeByStream: [{ streamId: "pension", amount: 6_000 }],
      }),
      year(67, { incomeByStream: [{ streamId: "pension", amount: 0 }] }),
    ],
    // The overview's estimate for the first year, at a blended 25%.
    budgetBreakdown: {
      totalMonthlyBudget: 1_000,
      monthlyPortfolioWithdrawal: 1_000,
      incomeStreams: [],
      effectiveTaxRate: 0.25,
    },
  };
  const row = (name: string) => screen.getByText(name).closest(".justify-between")!.textContent;
  const step = (name: string) => screen.getByRole("button", { name });

  it("starts at retirement and steps through the retirement years only", () => {
    renderOverview(null, null, overview, plan);
    expect(screen.getByText(/At age 65 —/)).toBeInTheDocument();
    expect(step("Previous year")).toBeDisabled();

    fireEvent.click(step("Next year"));
    fireEvent.click(step("Next year"));
    expect(screen.getByText(/At age 67 —/)).toBeInTheDocument();
    expect(step("Next year")).toBeDisabled();
    // The view is named for the year it shows once that is no longer the first.
    expect(screen.getByRole("button", { name: "At age 67" })).toBeInTheDocument();

    fireEvent.click(step("Previous year"));
    fireEvent.click(step("Previous year"));
    expect(screen.getByText(/At age 65 —/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "At retirement" })).toBeInTheDocument();
  });

  it("shows a picked year as core settled it: each stream, the draw, the gap and the tax", () => {
    renderOverview(null, null, overview, plan);
    expect(row("Pension")).toContain("Starts at 66");

    fireEvent.click(step("Next year"));
    expect(row("Pension")).toContain("$500/mo");
    expect(row("Pension")).toContain("50%");
    expect(row("Portfolio withdrawal")).toContain("$333/mo");
    expect(row("Unfunded spending")).toContain("$167/mo");
    expect(screen.getByText("Funding at age 66")).toBeInTheDocument();
    // The year's own tax, nothing, not the first year's blended estimate.
    expect(screen.queryByText("Withdrawal taxes")).not.toBeInTheDocument();

    // A stream listed as paying nothing is shown at nothing, not at its entered amount.
    fireEvent.click(step("Next year"));
    expect(row("Pension")).toContain("$0");
    expect(row("Pension")).not.toContain("$500");
  });

  it("has no year to step through when the plan never retires", () => {
    renderOverview(null, null, {
      ...overview,
      retirementStartAge: null,
      trajectory: [{ ...year(64), phase: "accumulation" }],
    });
    expect(screen.queryByRole("button", { name: "Next year" })).not.toBeInTheDocument();
  });
});
