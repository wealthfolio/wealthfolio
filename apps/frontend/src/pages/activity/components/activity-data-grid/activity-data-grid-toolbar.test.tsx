import type { ColumnDef, VisibilityState } from "@tanstack/react-table";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { DataGrid, useDataGrid } from "@wealthfolio/ui";
import { useState } from "react";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { ActivityDataGridToolbar } from "./activity-data-grid-toolbar";
import type { LocalTransaction } from "./types";
import { useGridColumnLayout } from "./use-grid-column-layout";

const ORDER_KEY = "grid-order-test";

class ResizeObserverStub {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
}
beforeAll(() => {
  vi.stubGlobal("ResizeObserver", ResizeObserverStub);
});
afterAll(() => {
  vi.unstubAllGlobals();
});

const column = (id: string): ColumnDef<LocalTransaction> => ({
  id,
  accessorKey: id,
  header: id,
  meta: { cell: { variant: "short-text" } },
});
// Defined in the edit grid's order: the first four are pinned, and so are the actions.
const columns: ColumnDef<LocalTransaction>[] = [
  { id: "select", header: () => null, cell: () => null, enableHiding: false },
  column("date"),
  column("accountName"),
  column("activityType"),
  column("isExternal"),
  column("assetSymbol"),
  column("instrumentType"),
  column("quantity"),
  column("comment"),
  { id: "actions", header: () => null, cell: () => null, enableHiding: false },
];

const data = [
  { id: "1", assetSymbol: "", instrumentType: "", quantity: "", comment: "" },
] as unknown as LocalTransaction[];
const onDataChange = vi.fn();

function Harness() {
  const [columnVisibility, setColumnVisibility] = useState<VisibilityState>({
    instrumentType: false,
  });
  const layout = useGridColumnLayout(columns, ORDER_KEY);
  const grid = useDataGrid<LocalTransaction>({
    data,
    columns,
    enablePaste: true,
    onDataChange,
    onColumnVisibilityChange: setColumnVisibility,
    onColumnOrderChange: layout.setColumnOrder,
    onColumnPinningChange: layout.setColumnPinning,
    state: {
      columnVisibility,
      columnOrder: layout.columnOrder,
      columnPinning: layout.columnPinning,
    },
  });
  return (
    <>
      <ActivityDataGridToolbar
        selectedRowCount={0}
        selectedPendingCount={0}
        hasUnsavedChanges={false}
        changesSummary={{ newCount: 0, updatedCount: 0, deletedCount: 0, totalPendingChanges: 0 }}
        isSaving={false}
        table={grid.table}
        hasCustomColumnOrder={layout.hasCustomColumnOrder}
        onAddRow={vi.fn()}
        onDeleteSelected={vi.fn()}
        onApproveSelected={vi.fn()}
        onSave={vi.fn()}
        onCancel={vi.fn()}
      />
      <button type="button" onClick={(e) => grid.tableMeta?.onCellClick?.(0, "assetSymbol", e)}>
        Focus symbol
      </button>
      <button
        type="button"
        onClick={() =>
          layout.setColumnOrder(["assetSymbol", "instrumentType", "comment", "quantity"])
        }
      >
        Move comment before quantity
      </button>
      <output data-testid="focused">{grid.focusedCell?.columnId ?? "none"}</output>
      <DataGrid {...grid} height={400} />
    </>
  );
}

const headers = () =>
  screen
    .getAllByRole("columnheader")
    .map((header) => header.textContent)
    .filter(Boolean);

const openPanel = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Columns" }));
  return screen.findByRole("dialog", { name: "Columns" });
};

describe("edit grid columns", () => {
  beforeEach(() => {
    localStorage.clear();
    onDataChange.mockClear();
  });

  it("hides a column and brings External back", async () => {
    const user = userEvent.setup();
    render(<Harness />);
    const panel = await openPanel(user);

    await user.click(within(panel).getByRole("checkbox", { name: "External" }));
    expect(headers()).not.toContain("isExternal");
    await user.click(within(panel).getByRole("checkbox", { name: "External" }));
    expect(headers()).toContain("isExternal");
  });

  it("moves columns within the pinned and unpinned groups, and remembers the order", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<Harness />);
    const panel = await openPanel(user);

    await user.click(within(panel).getByRole("button", { name: "Move Account up" }));
    await user.click(within(panel).getByRole("button", { name: "Move Comment up" }));
    const moved = [
      "accountName",
      "date",
      "activityType",
      "isExternal",
      "assetSymbol",
      "comment",
      "quantity",
    ];
    expect(headers()).toEqual(moved);
    // A pinned column stays among the pinned ones, and the other way round.
    expect(within(panel).getByRole("button", { name: "Move Type down" })).toBeDisabled();
    expect(within(panel).getByRole("button", { name: "Move External up" })).toBeDisabled();

    unmount();
    render(<Harness />);
    expect(headers()).toEqual(moved);

    const reopened = await openPanel(user);
    await user.click(within(reopened).getByRole("button", { name: "Reset column order" }));
    expect(headers()).toEqual([
      "date",
      "accountName",
      "activityType",
      "isExternal",
      "assetSymbol",
      "quantity",
      "comment",
    ]);
  });

  it("tabs to the next column on screen", async () => {
    // Comment sits right after Symbol, and Instrument between them is hidden.
    localStorage.setItem(
      ORDER_KEY,
      JSON.stringify(["assetSymbol", "instrumentType", "comment", "quantity"]),
    );
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
    await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));

    fireEvent.keyDown(screen.getByRole("grid"), { key: "Tab" });
    await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("comment"));
  });

  it("pastes into the columns on screen, not the hidden ones", async () => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { readText: vi.fn().mockResolvedValue("AAPL\t5") },
    });
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
    await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));
    fireEvent.keyDown(screen.getByRole("grid"), { key: "v", ctrlKey: true });

    await waitFor(() => expect(onDataChange).toHaveBeenCalled());
    expect(onDataChange.mock.lastCall?.[0]).toEqual([
      expect.objectContaining({ assetSymbol: "AAPL", instrumentType: "", quantity: "5" }),
    ]);
  });

  it.each(["c", "x"])(
    "copies in the order on screen after a selected column moves (%s)",
    async (key) => {
      const writeText = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
      data[0] = { ...data[0], quantity: "5", comment: "note" } as LocalTransaction;
      render(<Harness />);
      const grid = screen.getByRole("grid");
      fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
      await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));
      fireEvent.keyDown(grid, { key: "Tab" });
      fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true });
      fireEvent.keyDown(grid, { key: "c", ctrlKey: true });
      await waitFor(() => expect(writeText).toHaveBeenLastCalledWith("5\tnote"));

      // Not through the Columns panel: jsdom has no elementsFromPoint, so the grid keeps its
      // focused cell when the panel opens, takes focus back, and can close the panel.
      fireEvent.click(screen.getByRole("button", { name: "Move comment before quantity" }));
      fireEvent.keyDown(grid, { key, ctrlKey: true });
      await waitFor(() => expect(writeText).toHaveBeenLastCalledWith("note\t5"));
    },
  );

  it("keeps the selected cells when the Columns button is pressed", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    // jsdom has no elementsFromPoint, which the grid needs to handle a press outside it.
    Object.defineProperty(document, "elementsFromPoint", { configurable: true, value: () => [] });
    data[0] = { ...data[0], quantity: "5", comment: "note" };
    try {
      render(<Harness />);
      const grid = screen.getByRole("grid");
      fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
      await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));
      fireEvent.keyDown(grid, { key: "Tab" });
      fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true });

      fireEvent.mouseDown(screen.getByRole("button", { name: "Columns" }));
      fireEvent.keyDown(grid, { key: "c", ctrlKey: true });
      await waitFor(() => expect(writeText).toHaveBeenLastCalledWith("5\tnote"));

      // Any other press outside the grid lets go of the cells.
      fireEvent.mouseDown(document.body);
      await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("none"));
    } finally {
      Reflect.deleteProperty(document, "elementsFromPoint");
    }
  });

  it("keeps a pasted value in a cell that was also cut", async () => {
    let clipboard = "";
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        readText: () => Promise.resolve(clipboard),
        writeText: (text: string) => Promise.resolve(void (clipboard = text)),
      },
    });
    data[0] = { ...data[0], assetSymbol: "AAPL", quantity: "5", comment: "note" };
    render(<Harness />);
    const grid = screen.getByRole("grid");
    fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
    await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));
    fireEvent.keyDown(grid, { key: "Tab" });
    fireEvent.keyDown(grid, { key: "ArrowRight", shiftKey: true });
    fireEvent.keyDown(grid, { key: "x", ctrlKey: true });
    await waitFor(() => expect(clipboard).toBe("5\tnote"));

    // One column back, so Quantity is both cut and pasted into.
    fireEvent.click(screen.getByRole("button", { name: "Focus symbol" }));
    await waitFor(() => expect(screen.getByTestId("focused")).toHaveTextContent("assetSymbol"));
    fireEvent.keyDown(grid, { key: "v", ctrlKey: true });
    await waitFor(() => expect(onDataChange).toHaveBeenCalled());
    expect(onDataChange.mock.lastCall?.[0]).toEqual([
      expect.objectContaining({ assetSymbol: "5", quantity: "note", comment: "" }),
    ]);
  });
});
