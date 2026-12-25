import { fireEvent, render, screen, within } from "@testing-library/react";
import { createAmountFormatting, FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RetirementOverview } from "@/lib/types";
import { DEFAULT_RETIREMENT_PLAN } from "../lib/plan-adapter";
import DashboardPage from "./dashboard-page";

vi.mock("../components/sidebar-configurator", () => ({ SidebarConfigurator: () => null }));
vi.mock("../components/retirement-snapshot-table", () => ({ RetirementSnapshotTable: () => null }));

const privacy = vi.hoisted(() => ({ hidden: false }));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: privacy.hidden }),
}));

function renderOverview(
  lean: number | null,
  fat: number | null,
  overrides: Record<string, unknown> = {},
  plan = DEFAULT_RETIREMENT_PLAN,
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
          plannerMode="fire"
          isLoading={false}
          portfolioData={{ totalValue: 100_000, holdings: [], isLoading: false, error: null }}
          retirementOverview={overview}
        />
      </TooltipProvider>
    </FormattingProvider>,
  );
}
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

it("takes financial independence from the backend, not from its own comparison", () => {
  // The fixture's portfolio is 100,000 against a retire-today target of 500,000.
  renderOverview(null, null, { status: "achieved", fiReached: true });
  expect(screen.getAllByText("FI reached").length).toBeGreaterThan(0);
});

it("does not claim financial independence the backend has not reported", () => {
  renderOverview(null, null, { netFireTarget: 50_000, fiReached: false });
  expect(screen.queryByText("FI reached")).not.toBeInTheDocument();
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
