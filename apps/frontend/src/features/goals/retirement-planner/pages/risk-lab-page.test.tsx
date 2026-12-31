import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { TooltipProvider } from "@wealthfolio/ui/components/ui/tooltip";
import { beforeEach, expect, it, vi } from "vitest";
import { BackendError } from "@/lib/backend-error";
import type { RetirementOverview } from "@/lib/types";
import { DEFAULT_RETIREMENT_PLAN } from "../lib/plan-adapter";
import type { DecisionSensitivityCell, MonteCarloResult, StressTestResult } from "../types";
import RiskLabPage from "./risk-lab-page";

const adapters = vi.hoisted(() => ({
  compareRetirementProposal: vi.fn(),
  applyRetirementProposal: vi.fn(),
  compareRetirementMarketRisk: vi.fn(),
  replayRetirementMarketPath: vi.fn(),
  runRetirementDecisionSensitivityMap: vi.fn(),
  runRetirementMonteCarlo: vi.fn(),
  runRetirementSorr: vi.fn(),
  runRetirementStressTests: vi.fn(),
}));
vi.mock("@/adapters", () => adapters);
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

const cell = (overrides: Partial<DecisionSensitivityCell>): DecisionSensitivityCell => ({
  fiAge: 65,
  retirementStartAge: 65,
  fundedAtGoalAge: true,
  shortfallAtGoalAge: 0,
  portfolioAtHorizon: 0,
  ...overrides,
});

const overview = (taxable: number, taxDeferred: number) =>
  ({
    status: "on_track",
    successStatus: "on_track",
    portfolioNow: 100_000,
    retirementStartAge: 65,
    portfolioAtRetirementStart: 100_000,
    taxBucketBalances: { taxable, taxDeferred, taxFree: 0 },
  }) as unknown as RetirementOverview;

const page = (
  client: QueryClient,
  retirementOverview: RetirementOverview,
  plannerMode: "fire" | "traditional" = "traditional",
) => (
  <QueryClientProvider client={client}>
    <FormattingProvider locale="en-US">
      <TooltipProvider>
        <RiskLabPage
          plan={DEFAULT_RETIREMENT_PLAN}
          totalValue={100_000}
          isLoading={false}
          retirementOverview={retirementOverview}
          plannerMode={plannerMode}
          goalId="goal"
        />
      </TooltipProvider>
    </FormattingProvider>
  </QueryClientProvider>
);

beforeEach(() => {
  vi.clearAllMocks();
  adapters.runRetirementStressTests.mockResolvedValue([]);
  adapters.runRetirementMonteCarlo.mockResolvedValue({
    successRate: 1,
    medianFireAge: 65,
    percentiles: { p10: [], p25: [], p50: [], p75: [], p90: [] },
    ageAxis: [],
    finalPortfolioAtHorizon: { p10: 0, p25: 0, p50: 0, p75: 0, p90: 0 },
    nSimulations: 5_000,
  } satisfies MonteCarloResult);
  adapters.runRetirementDecisionSensitivityMap.mockImplementation(
    (_plan: unknown, _portfolio: number, map: string) =>
      Promise.resolve({
        rowLabel: map,
        columnLabel: "Age",
        rowLabels: ["a"],
        columnLabels: ["b", "c", "d"],
        rowValues: [1],
        columnValues: [1, 2, 3],
        baselineRow: 0,
        baselineColumn: 0,
        cells: [[cell({}), cell({}), cell({ fundedAtGoalAge: false })]],
      }),
  );
});

it("reruns every result when only the account tax mix changes", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { rerender } = render(page(client, overview(100_000, 0)));
  const maps = adapters.runRetirementDecisionSensitivityMap;
  await waitFor(() => expect(maps).toHaveBeenCalledTimes(2), { timeout: 3_000 });

  rerender(page(client, overview(0, 100_000)));
  await waitFor(() => expect(maps).toHaveBeenCalledTimes(4), { timeout: 3_000 });
  expect(adapters.runRetirementStressTests).toHaveBeenCalledTimes(2);
  expect(adapters.runRetirementMonteCarlo).toHaveBeenCalledTimes(2);
});

it("says a plan runs short only when it is not funded", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0)));
  // One unfunded cell in each of the two maps; the funded ones also end at zero.
  expect(await screen.findAllByText("Runs short", {}, { timeout: 3_000 })).toHaveLength(2);
});

it("marks the lower outcome as bad only when paths run short, not when they end at zero", async () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // Every path lasts and ends at zero, as when a pension pays for the plan.
  const { unmount } = render(page(client, overview(100_000, 0)));
  const lasting = await screen.findByText("Lower outcome", {}, { timeout: 3_000 });
  expect(lasting.nextElementSibling).not.toHaveClass("text-destructive");
  // The three figures are what is left after the last year, not what it opens with.
  expect(screen.getAllByText(/· end of age \d+$/)).toHaveLength(3);
  unmount();

  adapters.runRetirementMonteCarlo.mockResolvedValue({
    successRate: 0.5,
    medianFireAge: 65,
    percentiles: { p10: [], p25: [], p50: [], p75: [], p90: [] },
    ageAxis: [],
    finalPortfolioAtHorizon: { p10: 0, p25: 0, p50: 0, p75: 0, p90: 0 },
    nSimulations: 5_000,
  } satisfies MonteCarloResult);
  render(
    page(new QueryClient({ defaultOptions: { queries: { retry: false } } }), overview(100_000, 0)),
  );
  const short = await screen.findByText("Lower outcome", {}, { timeout: 3_000 });
  expect(short.nextElementSibling).toHaveClass("text-destructive");
});

// A plan whose retirement is paid in full, with a one-time bill left unpaid at 61
// on the way there. One stress and one map cell leave the same bill unpaid.
const paid = { fiAge: 65, retirementStartAge: 65, fundedAtGoalAge: true, shortfallAtGoalAge: 0 };
const billUnpaidStress: StressTestResult = {
  id: "save-less",
  label: "Save less",
  description: "",
  category: "saving",
  severity: "high",
  baseline: { ...paid, portfolioAtHorizon: 100_000 },
  stressed: { ...paid, portfolioAtHorizon: 90_000, savingShortfallAge: 61 },
  delta: { fiAgeYears: 0, shortfallAtGoalAge: 0, portfolioAtHorizon: -10_000 },
};

it.each(["traditional", "fire"] as const)(
  "names a one-time bill left unpaid before retirement in a %s plan",
  async (mode) => {
    adapters.runRetirementStressTests.mockResolvedValue([billUnpaidStress]);
    adapters.runRetirementDecisionSensitivityMap.mockResolvedValue({
      rowLabel: "Contribution",
      columnLabel: "Age",
      rowLabels: ["a"],
      columnLabels: ["b", "c"],
      rowValues: [1],
      columnValues: [1, 2],
      baselineRow: 0,
      baselineColumn: 0,
      cells: [[cell({ portfolioAtHorizon: 100_000 }), cell({ savingShortfallAge: 58 })]],
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      page(
        client,
        {
          ...overview(100_000, 0),
          status: "at_risk",
          successStatus: "shortfall",
          fundedAtGoalAge: true,
          fiAge: 65,
          desiredFireAge: 65,
          shortfallAtGoalAge: 0,
          savingShortfallAge: 61,
        },
        mode,
      ),
    );

    // The base plan is not called on track, nor short at retirement.
    const status = screen.getByText("short of a one-time bill at age 61");
    expect(status.parentElement).toHaveTextContent(
      "Your base plan is short of a one-time bill at age 61.",
    );
    expect(status).toHaveClass("text-destructive");
    // The stress says what went wrong, in both kinds of plan.
    const unpaid = await screen.findByText("Bill unpaid at 61", {}, { timeout: 3_000 });
    expect(unpaid).toHaveClass("text-destructive");
    // So does the cell of each map that leaves a bill unpaid.
    expect(await screen.findAllByText("Bill unpaid at 58", {}, { timeout: 3_000 })).toHaveLength(2);
  },
);

it("keeps a problem in retirement itself as the base status, and a moved FI age on the stress", async () => {
  adapters.runRetirementStressTests.mockResolvedValue([
    { ...billUnpaidStress, delta: { ...billUnpaidStress.delta, fiAgeYears: 2 } },
  ]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const short = {
    ...overview(100_000, 0),
    successStatus: "shortfall",
    shortfallAtGoalAge: 50_000,
    savingShortfallAge: 61,
  };
  const { unmount } = render(page(client, short));
  expect(screen.getByText("short at retirement")).toHaveClass("whitespace-nowrap");
  expect(screen.queryByText(/short of a one-time bill/)).toBeNull();
  unmount();

  render(page(client, { ...short, fundedAtGoalAge: false, fiAge: 67, desiredFireAge: 65 }, "fire"));
  expect(screen.queryByText(/short of a one-time bill/)).toBeNull();
  expect(screen.getAllByText("2 years late")[0]).toHaveClass("whitespace-nowrap");
  expect(await screen.findByText("↑+2 yr", {}, { timeout: 3_000 })).toBeInTheDocument();
  expect(screen.queryByText("Bill unpaid at 61")).toBeNull();
});

const crashPath = {
  label: "Base case",
  returns: [0.05],
  portfolioPath: [100_000],
  finalValue: 100_000,
  survived: true,
  failureAge: null,
  spendingShortfallAge: null,
};

it("drops crash paths worked out for another mode or another balance today", async () => {
  adapters.runRetirementSorr.mockResolvedValue([crashPath]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { rerender } = render(page(client, overview(100_000, 0)));
  fireEvent.click((await screen.findAllByRole("button", { name: "Run paths" }))[0]);
  await screen.findByRole("button", { name: "Refresh" });

  // The saved goal's paths start from its own projection: the same balance at
  // retirement reached another way is another run.
  rerender(page(client, overview(100_000, 0), "fire"));
  await screen.findAllByRole("button", { name: "Run paths" });
  rerender(page(client, overview(100_000, 0)));
  await screen.findByRole("button", { name: "Refresh" });
  rerender(page(client, { ...overview(100_000, 0), portfolioNow: 90_000 }));
  await screen.findAllByRole("button", { name: "Run paths" });
  expect(adapters.runRetirementSorr).toHaveBeenCalledTimes(1);
});

it("takes down the last crash paths when a refresh is refused as out of date", async () => {
  adapters.runRetirementSorr.mockResolvedValueOnce([crashPath]);
  adapters.runRetirementSorr.mockRejectedValue(new BackendError("RETIREMENT_PROJECTION_CHANGED"));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0)));
  fireEvent.click((await screen.findAllByRole("button", { name: "Run paths" }))[0]);
  fireEvent.click(await screen.findByRole("button", { name: "Refresh" }));
  expect(screen.getByText("Earliest shortfall")).toBeInTheDocument();

  await screen.findByText(/This plan has changed since the page loaded/);
  expect(screen.queryByText("Earliest shortfall")).toBeNull();
  expect(screen.queryByRole("button", { name: "Refresh" })).toBeNull();

  // Another failure, of another kind, does not bring them back.
  adapters.runRetirementSorr.mockRejectedValue(new Error("offline"));
  fireEvent.click(screen.getAllByRole("button", { name: "Run paths" })[0]);
  await screen.findByText("offline");
  expect(screen.queryByText("Earliest shortfall")).toBeNull();
});

it("shows no crash-path result when a run comes back with no paths", async () => {
  adapters.runRetirementSorr.mockResolvedValue([]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0)));
  fireEvent.click((await screen.findAllByRole("button", { name: "Run paths" }))[0]);
  await waitFor(() => expect(adapters.runRetirementSorr).toHaveBeenCalledTimes(1));
  await screen.findAllByRole("button", { name: "Run paths" });
  expect(screen.queryByText("Earliest shortfall")).toBeNull();
});

it("names a bill left unpaid at age zero on a stress result", async () => {
  adapters.runRetirementStressTests.mockResolvedValue([
    { ...billUnpaidStress, stressed: { ...billUnpaidStress.stressed, savingShortfallAge: 0 } },
  ]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0)));
  const unpaid = await screen.findByText("Bill unpaid at 0", {}, { timeout: 3_000 });
  expect(unpaid).toHaveClass("text-destructive");
});

it("names the unpaid bill on a stress result when the plan has no FI age to compare", async () => {
  adapters.runRetirementStressTests.mockResolvedValue([
    {
      ...billUnpaidStress,
      baseline: { ...billUnpaidStress.baseline, fiAge: null },
      stressed: { ...billUnpaidStress.stressed, fiAge: null },
      delta: { ...billUnpaidStress.delta, fiAgeYears: null },
    },
  ]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0), "fire"));
  const unpaid = await screen.findByText("Bill unpaid at 61", {}, { timeout: 3_000 });
  expect(unpaid).toHaveClass("text-destructive");
});

it("says to reload when the crash paths are refused as out of date, and does not ask again", async () => {
  adapters.runRetirementSorr.mockRejectedValue(new BackendError("RETIREMENT_PROJECTION_CHANGED"));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(page(client, overview(100_000, 0)));
  fireEvent.click((await screen.findAllByRole("button", { name: "Run paths" }))[0]);
  expect(
    await screen.findByText(
      "This plan has changed since the page loaded. Reload the page, then run the paths again.",
    ),
  ).toBeInTheDocument();
  expect(adapters.runRetirementSorr).toHaveBeenCalledTimes(1);
  expect(adapters.runRetirementSorr).toHaveBeenCalledWith(
    DEFAULT_RETIREMENT_PLAN,
    100_000,
    65,
    "goal",
  );
});
