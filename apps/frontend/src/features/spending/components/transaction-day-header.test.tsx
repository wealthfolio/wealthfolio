import { render, screen } from "@/test/render";
import { Table, TableBody } from "@wealthfolio/ui";
import { describe, expect, it, vi } from "vitest";

import type { CashActivity } from "../types/cash-activity";
import { groupRowsByDay, toRowVM } from "../lib/transactions-helpers";
import { TransactionDayHeader } from "./transaction-day-header";

function activity(overrides: Partial<CashActivity>): CashActivity {
  return {
    id: "activity-1",
    activityType: "WITHDRAWAL",
    activityDate: "2026-06-06T19:45:00.000Z",
    accountId: "account-1",
    amount: "64.97",
    currency: "USD",
    cashFlowBucket: "spending",
    assignments: [],
    splits: [],
    isUserModified: false,
    needsReview: false,
    netAmount: -64.97,
    status: "POSTED",
    createdAt: "2026-06-06T19:45:00.000Z",
    updatedAt: "2026-06-06T19:45:00.000Z",
    ...overrides,
  } as CashActivity;
}

function group(activities: Partial<CashActivity>[]) {
  const rows = activities.map((a) => toRowVM(activity(a), new Map()));
  return groupRowsByDay(rows, "UTC")[0];
}

function renderHeader(
  dayGroup: ReturnType<typeof group>,
  overrides: Partial<Parameters<typeof TransactionDayHeader>[0]> = {},
) {
  return render(
    <Table>
      <TableBody>
        <TransactionDayHeader
          group={dayGroup}
          appTimezone="UTC"
          selectionState={false}
          onToggleDay={vi.fn()}
          isPartial={false}
          {...overrides}
        />
      </TableBody>
    </Table>,
  );
}

describe("TransactionDayHeader", () => {
  it("spans exactly the six columns of the transactions table", () => {
    const { container } = renderHeader(group([{ id: "a" }]));

    const cells = [...container.querySelectorAll("td")];
    const spanned = cells.reduce((total, cell) => total + (cell.colSpan || 1), 0);
    expect(spanned).toBe(6);
  });

  it.each([
    // The net's cell sits at the amount's place, after the checkbox.
    [["name", "amount", "time", "category"], 2, 6],
    [["time", "name", "category", "amount", "balance"], 2, 7],
    // Without the name before the amount there is no room, so the date's cell holds both.
    [["time", "amount", "name", "category"], 1, 6],
    [["amount", "name"], 1, 4],
  ] as const)("places the net for the columns %j", (columns, netCell, total) => {
    const { container } = renderHeader(group([{ id: "a" }]), { columns });

    const cells = [...container.querySelectorAll("td")];
    expect(cells.reduce((sum, cell) => sum + (cell.colSpan || 1), 0)).toBe(total);
    expect(cells[netCell]).toHaveTextContent("-$64.97");
    // Away from the amounts, the net says what it is.
    expect(screen.getByText("Net").classList.contains("sr-only")).toBe(netCell === 2);
    if (netCell === 2) {
      expect(cells[0].colSpan + cells[1].colSpan - 1).toBe(columns.indexOf("amount" as never));
    }
  });

  it("shows the day, its count and its net", () => {
    renderHeader(group([{ id: "a" }, { id: "b", amount: "35.03", netAmount: -35.03 }]));

    expect(screen.getByText("Saturday, Jun 6, 2026")).toBeInTheDocument();
    expect(screen.getByText("2 transactions")).toBeInTheDocument();
    // The total is unlabelled on screen; "Net" is carried as visually-hidden
    // text. Asserted through the rendered text rather than `getByLabelText`,
    // which also matches an `aria-label` on a bare span — something browsers
    // discard, so the query passed while screen readers heard nothing.
    expect(screen.getByText("Net").parentElement).toHaveTextContent("-$100.00");
  });

  it("hides the count and net for a day that is still loading more rows", () => {
    renderHeader(group([{ id: "a" }]), { isPartial: true });

    expect(screen.getByText("Saturday, Jun 6, 2026")).toBeInTheDocument();
    expect(screen.queryByText("Net")).not.toBeInTheDocument();
  });

  it("omits a count that would only restate the single row below it", () => {
    renderHeader(group([{ id: "a" }]));

    expect(screen.getByText("Saturday, Jun 6, 2026")).toBeInTheDocument();
    expect(screen.queryByText("1 transaction")).not.toBeInTheDocument();
    expect(screen.getByText("Net").parentElement).toHaveTextContent("-$64.97");
  });

  it("draws a dash, not a tick, when only part of the day is selected", () => {
    renderHeader(group([{ id: "a" }, { id: "b" }]), { selectionState: "indeterminate" });

    const checkbox = screen.getByRole("checkbox");
    expect(checkbox).toHaveAttribute("aria-checked", "mixed");
    expect(checkbox.querySelector(".lucide-minus")).not.toBeNull();
    expect(checkbox.querySelector(".lucide-check")).toBeNull();
  });

  it("omits the net when the day mixes currencies", () => {
    renderHeader(group([{ id: "a" }, { id: "b", currency: "EUR", netAmount: -30 }]));

    expect(screen.getByText("2 transactions")).toBeInTheDocument();
    expect(screen.queryByText("Net")).not.toBeInTheDocument();
  });
});
