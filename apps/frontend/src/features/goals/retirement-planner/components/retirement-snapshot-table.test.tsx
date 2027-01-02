import { render, screen } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { expect, it, vi } from "vitest";
import type { RetirementTrajectoryPoint } from "@/lib/types";
import { RetirementSnapshotTable } from "./retirement-snapshot-table";

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

const row = (year: number, yearFraction: number): RetirementTrajectoryPoint => ({
  age: 45 + year - 2026,
  year,
  yearFraction,
  phase: "accumulation",
  portfolioStart: 100_000,
  annualContribution: 24_000 * yearFraction,
  annualIncome: 0,
  annualExpenses: 0,
  netWithdrawalFromPortfolio: 0,
  portfolioEnd: 100_000 + 24_000 * yearFraction,
  requiredCapital: null,
  pensionAssets: 0,
});

function renderTable(snapshots: RetirementTrajectoryPoint[]) {
  render(
    <FormattingProvider locale="en-US">
      <RetirementSnapshotTable
        snapshots={snapshots}
        hasPensionFunds={false}
        incomeStartAges={new Set()}
        fiAge={null}
        phaseLabel="Retirement"
        currency="USD"
        scaleForModeAtAge={(value) => value}
      />
    </FormattingProvider>,
  );
}

it("says this year's row runs only from today, in the note and on the row", () => {
  renderTable([row(2026, 5 / 365), row(2027, 1), row(2028, 1)]);

  expect(
    screen.getByText(
      "2026 runs from today to December 31, so its amounts cover only that part of the year.",
    ),
  ).toBeInTheDocument();
  // Once on the phone layout and once in the table.
  expect(screen.getAllByText("from today")).toHaveLength(2);
});

it("labels nothing when every row is a whole year", () => {
  renderTable([row(2026, 1), row(2027, 1)]);

  expect(screen.queryByText(/runs from today/)).not.toBeInTheDocument();
  expect(screen.queryByText("from today")).not.toBeInTheDocument();
});
