import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider, useMutation } from "@tanstack/react-query";
import { FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { Activity } from "react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { expect, it, vi } from "vitest";
import type { Goal, SaveUpOverviewDTO } from "@/lib/types";
import GoalDetailPage from "./goal-detail-page";

const mocks = vi.hoisted(() => ({
  useDeleteGoal: (() => undefined) as () => unknown,
  overviewError: null as Error | null,
  overviewFetching: false,
  refetchOverview: vi.fn(),
  saveUpOverview: undefined as SaveUpOverviewDTO | undefined,
  save: vi.fn((_content: Blob, _name: string) => Promise.resolve(true)),
}));

const goal: Goal = {
  id: "goal-1",
  goalType: "custom_save_up",
  title: "Sabbatical",
  statusLifecycle: "active",
  statusHealth: "on_track",
  priority: 0,
  summaryCurrentValue: 1000,
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:00:00Z",
} as Goal;

vi.mock("../hooks/use-goal-detail", () => ({
  useGoalDetail: () => ({
    goal,
    plan: goal.goalType === "retirement" ? { planKind: "retirement", settingsJson: "{}" } : null,
    fundingRules: [],
    isLoading: false,
    error: null,
  }),
  useGoalPlanMutations: () => ({ savePlanMutation: { mutate: vi.fn() } }),
  useRetirementOverview: () => ({
    error: mocks.overviewError,
    isFetching: mocks.overviewFetching,
    refetch: mocks.refetchOverview,
    data: {
      portfolioNow: 1000,
      status: "on_track",
      trajectory: [
        {
          age: 30,
          year: 2026,
          phase: "accumulation",
          portfolioStart: 1000,
          portfolioEnd: 2200,
          annualContribution: 1200,
          annualIncome: 0,
          annualExpenses: 0,
          netWithdrawalFromPortfolio: 0,
          requiredCapital: 10000,
          pensionAssets: 0,
        },
      ],
      portfolioAtGoalAge: 8000,
      requiredCapitalAtGoalAge: 10000,
    },
  }),
  useSaveUpOverview: () => ({ data: mocks.saveUpOverview }),
}));
vi.mock("../hooks/use-goals", () => ({
  useGoalMutations: () => ({ deleteMutation: mocks.useDeleteGoal() }),
  useGoals: () => ({ goals: [] }),
}));
vi.mock("@/adapters", async (original) => ({
  ...(await original<typeof import("@/adapters")>()),
  openFileSaveDialog: mocks.save,
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "UTC", baseCurrency: "USD" } }),
}));
vi.mock("@/features/goals/retirement-planner/hooks/use-portfolio", () => ({
  usePortfolioData: () => ({ holdings: [], totalValue: 1000, isLoading: false, error: null }),
}));
vi.mock("@/features/goals/retirement-planner/pages/risk-lab-page", () => ({
  default: () => <p>Market paths</p>,
}));
vi.mock("../save-up/components/save-up-detail", () => ({ default: () => null }));
vi.mock("../components/goal-funding-editor", () => ({
  GoalFundingEditor: ({ fundingReviewOpen }: { fundingReviewOpen?: boolean }) =>
    fundingReviewOpen ? <div>Reviewing saved shares</div> : <button>Change funding</button>,
}));
vi.mock("../components/goal-edit-dialog", () => ({ GoalEditDialog: () => null }));
// The page's actions, as plain buttons.
vi.mock("@/components/action-palette", () => ({
  ActionPalette: ({ groups }: { groups: { items: { label: string; onClick: () => void }[] }[] }) =>
    groups
      .flatMap((group) => group.items)
      .map((item) => (
        <button key={item.label} type="button" onClick={item.onClick}>
          {item.label}
        </button>
      )),
}));

it("goes back to the goals once a delete ends while the screen is out of sight", async () => {
  // On a phone, a screen left for another tab is a hidden <Activity>.
  let finish: () => void = () => undefined;
  const deleted = new Promise<void>((resolve) => (finish = resolve));
  mocks.useDeleteGoal = () => useMutation({ mutationFn: () => deleted });
  const client = new QueryClient();
  const page = (hidden: boolean) => (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/goals/goal-1"]}>
        <Routes>
          <Route
            path="/goals/:goalId"
            element={
              <Activity mode={hidden ? "hidden" : "visible"}>
                <GoalDetailPage />
              </Activity>
            }
          />
          <Route path="/goals" element={<p>Goals list</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>
  );
  const deleteStatus = () => client.getMutationCache().getAll()[0]?.state.status;
  const { rerender } = render(page(false));
  fireEvent.click(screen.getByRole("button", { name: "Delete goal" }));
  fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
  await waitFor(() => expect(deleteStatus()).toBe("pending"));

  rerender(page(true));
  act(() => finish());
  await waitFor(() => expect(deleteStatus()).toBe("success"));
  expect(screen.queryByText("Goals list")).not.toBeInTheDocument();

  rerender(page(false));
  await waitFor(() => expect(screen.getByText("Goals list")).toBeInTheDocument());
});

it("exports the save-up projection only once the goal has one", async () => {
  mocks.useDeleteGoal = () => ({ isSuccess: false, isPending: false, mutate: vi.fn() });
  const page = () => (
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={["/goals/goal-1"]}>
        <Routes>
          <Route path="/goals/:goalId" element={<GoalDetailPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>
  );
  mocks.saveUpOverview = undefined;
  const { unmount } = render(page());
  expect(screen.queryByRole("button", { name: "Export projection" })).not.toBeInTheDocument();
  unmount();

  mocks.saveUpOverview = {
    currentValue: 1000,
    targetAmount: 5000,
    progress: 0.2,
    health: "on_track",
    projectedValueAtTargetDate: 5200,
    requiredMonthlyContribution: 300,
    projectedCompletionDate: "2027-06-30",
    trajectory: [
      {
        date: "2026-11-08",
        nominal: 1000,
        optimistic: 1000,
        pessimistic: 1000,
        target: 5000,
        needed: 950,
      },
    ],
  };
  render(page());
  fireEvent.click(screen.getByRole("button", { name: "Export projection" }));
  await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));
  const [file, name] = mocks.save.mock.calls[0];
  expect(name).toMatch(/^goal-projection_sabbatical_\d{4}-\d{2}-\d{2}\.csv$/);
  const csv = await file.text();
  expect(csv).toContain('"2026-11-08","1000.00","1000.00","1000.00","5000.00","950.00"');
  expect(csv).toContain('"Goal","Sabbatical"');
  mocks.saveUpOverview = undefined;
});

it("shows an unavailable goal with a Health Center link and keeps editing accessible", () => {
  mocks.useDeleteGoal = () => ({ isSuccess: false, isPending: false, mutate: vi.fn() });
  goal.summaryCurrentValue = undefined;
  try {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter initialEntries={["/goals/goal-1"]}>
          <Routes>
            <Route path="/goals/:goalId" element={<GoalDetailPage />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    expect(screen.getByText("N/A")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Change funding" })).toBeInTheDocument();
    expect(
      screen.getByRole("link", { name: "Review the details in the Health Center." }),
    ).toHaveAttribute("href", "/health");
    expect(screen.getByRole("button", { name: "Edit goal" })).toBeInTheDocument();
  } finally {
    goal.summaryCurrentValue = 1000;
  }
});

function retirementPage() {
  const client = new QueryClient();
  const page = () => (
    <QueryClientProvider client={client}>
      <FormattingProvider locale="en-US">
        <TooltipProvider>
          <MemoryRouter initialEntries={["/goals/goal-1"]}>
            <Routes>
              <Route path="/goals/:goalId" element={<GoalDetailPage />} />
            </Routes>
          </MemoryRouter>
        </TooltipProvider>
      </FormattingProvider>
    </QueryClientProvider>
  );
  return page;
}

it("keeps the draft and account review available during an incomplete valuation", () => {
  mocks.useDeleteGoal = () => ({ isSuccess: false, isPending: false, mutate: vi.fn() });
  const page = retirementPage();
  const original = { ...goal };
  try {
    goal.goalType = "retirement";
    const { rerender } = render(page());
    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByRole("button", { name: /^Living/ }));
    const endAge = () => screen.getByRole("textbox", { name: /^To age/ });
    fireEvent.change(endAge(), { target: { value: "78" } });
    expect(screen.getByRole("button", { name: "Export projection" })).toBeVisible();
    goal.summaryCurrentValue = undefined;
    rerender(page());
    expect(screen.getByText("N/A")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Export projection" })).toBeNull();
    expect(screen.queryByText("Counted today")).toBeNull();
    expect(screen.getByRole("link", { name: /Health Center/ })).toHaveAttribute("href", "/health");
    expect(endAge()).toHaveValue("78");
    fireEvent.click(screen.getByRole("button", { name: "Review accounts" }));
    expect(screen.getByText("Reviewing saved shares")).toBeVisible();
    goal.summaryCurrentValue = 1000;
    rerender(page());
    expect(endAge()).toHaveValue("78");
    expect(screen.getByText("Counted today")).toBeVisible();
    expect(screen.getByRole("button", { name: "Export projection" })).toBeVisible();
    mocks.overviewError = new Error("Projection refresh failed");
    rerender(page());
    expect(screen.getByText("Projection refresh failed")).toBeVisible();
    expect(screen.queryByText("Counted today")).toBeNull();
    expect(screen.queryByRole("button", { name: "Export projection" })).toBeNull();
    expect(endAge()).toHaveValue("78");
  } finally {
    mocks.overviewError = null;
    Object.assign(goal, original);
  }
});

it("keeps the Overview draft when retrying a failed refresh from What If", () => {
  mocks.useDeleteGoal = () => ({ isSuccess: false, isPending: false, mutate: vi.fn() });
  const page = retirementPage();
  const original = { ...goal };
  try {
    goal.goalType = "retirement";
    const { rerender } = render(page());
    fireEvent.click(screen.getAllByText("What If")[0]);
    expect(screen.getByText("Market paths")).toBeVisible();
    mocks.overviewError = new Error("Projection refresh failed");
    rerender(page());
    expect(screen.getByText("Projection refresh failed")).toBeVisible();
    expect(screen.queryByText("Market paths")).toBeNull();
    expect(screen.getByRole("button", { name: "Review accounts" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Edit Retirement Spending" }));
    fireEvent.click(screen.getByRole("button", { name: /^Living/ }));
    const endAge = () => screen.getByRole("textbox", { name: /^To age/ });
    fireEvent.change(endAge(), { target: { value: "78" } });
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(mocks.refetchOverview).toHaveBeenCalledTimes(1);
    mocks.overviewFetching = true;
    rerender(page());
    expect(screen.getByRole("button", { name: "Retry" })).toBeDisabled();

    mocks.overviewFetching = false;
    mocks.overviewError = null;
    rerender(page());
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByText("Counted today")).toBeVisible();
    expect(endAge()).toHaveValue("78");
  } finally {
    mocks.overviewFetching = false;
    mocks.overviewError = null;
    Object.assign(goal, original);
  }
});
