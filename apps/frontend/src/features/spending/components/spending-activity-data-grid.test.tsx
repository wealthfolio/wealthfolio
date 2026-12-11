import { ActivityType } from "@/lib/constants";
import type { ActivityBulkMutationRequest, Account } from "@/lib/types";
import { act, fireEvent, render, screen } from "@/test/render";
import type { Cell, TableMeta } from "@tanstack/react-table";
import { DataGridCell, type useDataGrid } from "@wealthfolio/ui";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { SpendingGridRow } from "../lib/spending-grid";
import type { CashActivity } from "../types/cash-activity";
import type { PayeeValue } from "../types/payee";
import { SpendingActivityDataGrid } from "./spending-activity-data-grid";

type GridOptions = Parameters<typeof useDataGrid<SpendingGridRow>>[0];

const harness = vi.hoisted(() => ({
  options: undefined as unknown as GridOptions,
  table: undefined as unknown as ReturnType<typeof useDataGrid<SpendingGridRow>>["table"],
  toolbar: undefined as unknown as {
    onSave: () => Promise<void>;
    onCancel: () => void;
    hasUnsavedChanges: boolean;
    onAddRow: () => void;
    selectionActions?: ReactNode;
  },
  payeePopover: undefined as unknown as {
    onSelect: (payee: PayeeValue) => Promise<void>;
    onClear: () => Promise<void>;
    onResume?: () => Promise<void>;
  },
  payeeCommand: undefined as unknown as {
    suggestedName?: string | null;
    onSelect: (payee: PayeeValue) => void;
    onClear: () => void;
    onResume?: () => void;
  },
  setPayee: vi.fn(),
  resumePayee: vi.fn(),
  restorePayees: vi.fn(),
  restoreCleared: vi.fn(),
  sonnerSuccess: vi.fn(),
  saveActivities: vi.fn(),
  bulkAssign: vi.fn(),
  unassign: vi.fn(),
  toast: vi.fn(),
}));

vi.mock("@wealthfolio/ui", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@wealthfolio/ui")>();
  return {
    ...actual,
    DataGrid: () => null,
    useDataGrid: (options: GridOptions) => {
      harness.options = options;
      const grid = actual.useDataGrid(options);
      harness.table = grid.table;
      return grid;
    },
  };
});
vi.mock("@wealthfolio/ui/components/ui/use-toast", () => ({ toast: harness.toast }));
vi.mock("sonner", () => ({ toast: { success: harness.sonnerSuccess, error: vi.fn() } }));
vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn(), debug: vi.fn(), trace: vi.fn() },
}));
vi.mock("@/pages/activity/components/activity-data-grid/activity-data-grid-toolbar", () => ({
  ActivityDataGridToolbar: (props: typeof harness.toolbar) => {
    harness.toolbar = props;
    return props.selectionActions;
  },
}));
vi.mock("./payee-picker", () => ({
  PayeePopover: (props: typeof harness.payeePopover) => {
    harness.payeePopover = props;
    return <span data-testid="payee-action" />;
  },
  PayeeCommand: (props: typeof harness.payeeCommand) => {
    harness.payeeCommand = props;
    return <span data-testid="payee-list" />;
  },
}));
vi.mock("@/pages/activity/hooks/use-activity-mutations", () => ({
  useActivityMutations: () => ({
    saveActivitiesMutation: { mutateAsync: harness.saveActivities, isPending: false },
  }),
}));
vi.mock("../hooks/use-cash-activities", () => ({
  useBulkAssignCategories: () => ({ mutateAsync: harness.bulkAssign }),
}));
vi.mock("../adapters/cash-activities", () => ({ unassignActivityCategory: harness.unassign }));
vi.mock("@tanstack/react-query", () => ({
  useQueryClient: () => ({ invalidateQueries: vi.fn() }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));

const ACCOUNT = {
  id: "cash",
  name: "Checking",
  accountType: "CASH",
  currency: "USD",
  isActive: true,
} as Account;

function activity(overrides: Partial<CashActivity> = {}): CashActivity {
  return {
    id: "a1",
    accountId: "cash",
    activityType: "WITHDRAWAL",
    status: "POSTED",
    activityDate: "2026-10-01T12:00:00.000Z",
    amount: "25",
    currency: "USD",
    isUserModified: false,
    needsReview: false,
    createdAt: "2026-10-01T12:00:00.000Z",
    updatedAt: "2026-10-01T12:00:00.000Z",
    cashFlowBucket: "spending",
    assignments: [
      {
        id: "asg",
        activityId: "a1",
        taxonomyId: "spending_categories",
        categoryId: "food",
        weight: 1,
        source: "manual",
        createdAt: "",
        updatedAt: "",
      },
    ],
    splits: [],
    netAmount: -25,
    ...overrides,
  } as CashActivity;
}

const NOTHING_SAVED = { created: [], updated: [], deleted: [], createdMappings: [], errors: [] };

function renderGrid(items: CashActivity[]) {
  render(
    <SpendingActivityDataGrid
      onSetPayee={harness.setPayee}
      onResumePayee={harness.resumePayee}
      onRestorePayees={harness.restorePayees}
      onRestoreCleared={harness.restoreCleared}
      items={items}
      accounts={[ACCOUNT]}
      categories={new Map()}
      sorting={[{ id: "date", desc: true }]}
      onSortingChange={() => undefined}
      pageIndex={0}
      pageSize={50}
      pageCount={1}
      totalRowCount={items.length}
      isFetching={false}
      onPageChange={() => undefined}
      onPageSizeChange={() => undefined}
      onRefetch={() => Promise.resolve()}
      onEdit={() => undefined}
      onEditSplits={() => undefined}
      onMarkReimbursement={() => undefined}
      onDuplicateTransfer={() => undefined}
      onLinkTransfer={() => undefined}
      onUnlinkTransfer={() => undefined}
      onLoanPayment={() => undefined}
    />,
  );
}

const rows = () => harness.options.data;

function edit(id: string, patch: Partial<SpendingGridRow>) {
  act(() => {
    harness.options.onDataChange?.(
      rows().map((row) => (row.id === id ? { ...row, ...patch } : row)),
    );
  });
}

async function save() {
  await act(async () => {
    await harness.toolbar.onSave();
  });
}

describe("SpendingActivityDataGrid", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    harness.saveActivities.mockResolvedValue(NOTHING_SAVED);
    harness.bulkAssign.mockResolvedValue([]);
    harness.setPayee.mockResolvedValue(true);
    harness.resumePayee.mockResolvedValue(true);
  });

  it("changes the payee of saved rows only, and keeps the grid's edits", async () => {
    renderGrid([
      activity({
        id: "a1",
        payee: { id: "p-1", name: "Cafe" },
        payeeLink: { payeeId: "p-1", source: "import" },
      }),
      activity({ id: "a2", payeeByHand: true }),
      activity({
        id: "moved",
        activityType: "TRANSFER_OUT",
        cashFlowBucket: "neutral",
        transferLinkStatus: "linked",
        payee: { id: "p-1", name: "Cafe" },
      }),
    ]);
    const payeeOf = (id: string) => {
      const column = harness.options.columns.find((item) => item.id === "payee") as unknown as {
        accessorFn: (row: SpendingGridRow) => string;
      };
      return column.accessorFn(rows().find((row) => row.id === id)!);
    };
    expect([payeeOf("a1"), payeeOf("a2"), payeeOf("moved")]).toEqual(["Cafe", "", ""]);
    expect(screen.queryByTestId("payee-action")).not.toBeInTheDocument();

    edit("a1", { comment: "Edited" });
    act(() => void harness.options.onRowAdd?.(undefined as never));
    const added = rows().find((row) => row.isNew)!;
    const select = (ids: string[]) =>
      act(() => harness.table.setRowSelection(Object.fromEntries(ids.map((id) => [id, true]))));
    select([added.id, "moved"]);
    expect(screen.queryByTestId("payee-action")).not.toBeInTheDocument();

    // Only a payee set by hand can be reset.
    select(["a1"]);
    expect(harness.payeePopover.onResume).toBeUndefined();
    select([added.id, "a1", "a2", "moved"]);
    await act(() => harness.payeePopover.onSelect({ id: "p-2" }));
    await act(() => harness.payeePopover.onClear());
    await act(() => harness.payeePopover.onResume!());
    expect(harness.setPayee.mock.calls).toEqual([
      [["a1", "a2"], { id: "p-2" }],
      [["a1", "a2"], null],
    ]);
    // Only the row whose payee was set by hand.
    expect(harness.resumePayee).toHaveBeenCalledExactlyOnceWith(["a2"]);
    // A new payee has no way back; "No payee" and the reset do.
    const undos = harness.sonnerSuccess.mock.calls.map(([, options]) => options?.action);
    expect(undos[0]).toBeUndefined();
    act(() => undos[1].onClick());
    // Each row gets back the payee row it had, with its source.
    expect(harness.restoreCleared).toHaveBeenCalledExactlyOnceWith([
      { activityId: "a1", link: { payeeId: "p-1", source: "import" } },
      { activityId: "a2", link: null },
    ]);
    act(() => undos[2].onClick());
    expect(harness.restorePayees).toHaveBeenCalledExactlyOnceWith([
      { activityId: "a2", payeeId: null },
    ]);

    expect(harness.saveActivities).not.toHaveBeenCalled();
    expect(rows().find((row) => row.id === "a1")?.comment).toBe("Edited");
    expect(rows()).toContainEqual(expect.objectContaining({ id: added.id, isNew: true }));
  });

  it("sets and clears a saved row's payee from its own cell, saved at once", async () => {
    renderGrid([
      activity({ id: "a1", payee: { id: "p-1", name: "Cafe" } }),
      activity({ id: "a2", payeeByHand: true, suggestedPayeeName: "Corner" }),
      activity({
        id: "moved",
        activityType: "TRANSFER_OUT",
        cashFlowBucket: "neutral",
        transferLinkStatus: "linked",
        payee: { id: "p-1", name: "Cafe" },
      }),
    ]);
    // Drawn as the grid draws it: the column's own cell inside the grid's.
    const column = harness.options.columns.find((item) => item.id === "payee")!;
    const meta = { onCellEditingStart: vi.fn(), onCellEditingStop: vi.fn() };
    const renderCell = (id: string, isEditing: boolean) => {
      const row = { id, original: rows().find((item) => item.id === id)! };
      const cell = {
        getValue: () => undefined,
        column: { id: "payee", columnDef: column },
        row,
        getContext: () => ({ row }),
      } as unknown as Cell<SpendingGridRow, unknown>;
      return render(
        <DataGridCell
          cell={cell}
          tableMeta={meta as TableMeta<SpendingGridRow>}
          rowIndex={0}
          columnId="payee"
          rowHeight="short"
          isEditing={isEditing}
          isFocused
          isSelected={false}
          isSearchMatch={false}
          isActiveSearchMatch={false}
          readOnly={false}
        />,
      );
    };
    const gridCell = () => document.querySelector("[data-slot=grid-cell-wrapper]")!;

    // A transfer between the user's accounts has no payee to set.
    let view = renderCell("moved", true);
    expect(screen.queryByTestId("payee-list")).not.toBeInTheDocument();
    fireEvent.keyDown(gridCell(), { key: "Enter" });
    expect(meta.onCellEditingStart).not.toHaveBeenCalled();
    view.unmount();

    // Enter on the cell edits it, and the list opens with the edit.
    view = renderCell("a1", false);
    expect(gridCell()).toHaveTextContent("Cafe");
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.queryByTestId("payee-list")).not.toBeInTheDocument();
    fireEvent.keyDown(gridCell(), { key: "Enter" });
    expect(meta.onCellEditingStart).toHaveBeenCalledExactlyOnceWith(0, "payee");
    view.unmount();
    view = renderCell("a1", true);
    expect(screen.getByTestId("payee-list")).toBeInTheDocument();
    expect(harness.payeeCommand.onResume).toBeUndefined();
    view.unmount();

    view = renderCell("a2", true);
    expect(harness.payeeCommand).toMatchObject({ suggestedName: "Corner" });
    await act(async () => harness.payeeCommand.onSelect({ name: "Corner" }));
    // A choice ends the edit, which closes the list.
    expect(meta.onCellEditingStop).toHaveBeenCalledOnce();
    await act(async () => harness.payeeCommand.onResume!());
    expect(harness.setPayee).toHaveBeenCalledExactlyOnceWith(["a2"], { name: "Corner" });
    expect(harness.resumePayee).toHaveBeenCalledExactlyOnceWith(["a2"]);
    view.unmount();

    // Delete in the cells clears only a payee there is, and is no grid edit.
    harness.setPayee.mockClear();
    const index = (id: string) => rows().findIndex((row) => row.id === id);
    const cleared = new Map(
      ["a1", "a2", "moved"].map((id) => [index(id), [{ columnId: "payee", value: "" }]]),
    );
    await act(async () =>
      harness.options.onDataChange?.(
        rows().map((row) => ({ ...row, payee: "" })),
        cleared,
      ),
    );
    expect(harness.setPayee).toHaveBeenCalledExactlyOnceWith(["a1"], null);
    expect(harness.toolbar.hasUnsavedChanges).toBe(false);
  });

  it("clears no payee when the grid refuses the clear", async () => {
    renderGrid([
      activity({ id: "a1", payee: { id: "p-1", name: "Cafe" } }),
      activity({ id: "moved", activityType: "TRANSFER_OUT", cashFlowBucket: "neutral" }),
    ]);
    // Clearing every cell also clears the transfer's type, which is refused.
    const cleared = new Map(rows().map((_, index) => [index, [{ columnId: "payee", value: "" }]]));
    await act(async () =>
      harness.options.onDataChange?.(
        rows().map((row) => ({ ...row, activityType: "" as ActivityType })),
        cleared,
      ),
    );
    expect(harness.toast).toHaveBeenCalledOnce();
    expect(harness.setPayee).not.toHaveBeenCalled();
  });

  it("saves a category-only edit as one category batch and no activity write", async () => {
    renderGrid([activity()]);
    edit("a1", { categoryId: "rent" });
    await save();

    expect(harness.saveActivities).not.toHaveBeenCalled();
    expect(harness.bulkAssign).toHaveBeenCalledWith([
      { activityId: "a1", taxonomyId: "spending_categories", categoryId: "rent" },
    ]);
  });

  it("saves an amount edit through the shared activity save and writes no category", async () => {
    harness.saveActivities.mockResolvedValue({
      ...NOTHING_SAVED,
      updated: [{ id: "a1" }],
    });
    renderGrid([activity()]);
    edit("a1", { amount: "12.5" });
    await save();

    const request = harness.saveActivities.mock.calls[0][0] as ActivityBulkMutationRequest;
    expect(request.updates).toHaveLength(1);
    expect(request.updates?.[0]).toMatchObject({ id: "a1", amount: "12.5" });
    expect(harness.bulkAssign).not.toHaveBeenCalled();
  });

  it("turns a new credit on a cash account into an external reimbursement", async () => {
    harness.saveActivities.mockResolvedValue({ ...NOTHING_SAVED, updated: [{ id: "a1" }] });
    renderGrid([activity({ assignments: [] })]);
    edit("a1", { activityType: ActivityType.CREDIT });
    await save();

    const update = (harness.saveActivities.mock.calls[0][0] as ActivityBulkMutationRequest)
      .updates?.[0];
    expect(update?.subtype).toBe("REIMBURSEMENT");
    expect(JSON.parse(update?.metadata as string)).toEqual({ flow: { is_external: true } });
  });

  it("edits the description beside the note", () => {
    renderGrid([activity({ notes: "Weekly shop", description: "CARD TESCO 3021" })]);

    edit("a1", { description: "Tesco" });
    expect(rows()[0].description).toBe("Tesco");
    expect(rows()[0].comment).toBe("Weekly shop");
    expect(harness.toolbar.hasUnsavedChanges).toBe(true);
  });

  it("refuses a category edit on a split row and leaves the row unchanged", () => {
    renderGrid([activity({ splits: [{ id: "s1" }] as CashActivity["splits"] })]);
    edit("a1", { categoryId: "rent" });

    expect(harness.toast).toHaveBeenCalledWith({ description: "spending:split.categoryProtected" });
    expect(rows()[0].categoryId).toBe("");
  });

  it("refuses a type change while a category pick waits to be saved", () => {
    renderGrid([activity()]);
    edit("a1", { categoryId: "rent" });
    edit("a1", { activityType: ActivityType.FEE });

    expect(harness.toast).toHaveBeenLastCalledWith({
      description: "spending:grid.saveCategoryFirst",
    });
    expect(rows()[0]).toMatchObject({ activityType: "WITHDRAWAL", categoryId: "rent" });
  });

  it("does not write categories when the activity save fails", async () => {
    harness.saveActivities.mockRejectedValue(new Error("offline"));
    renderGrid([activity()]);
    edit("a1", { amount: "30" });
    edit("a1", { categoryId: "rent" });
    await save();

    expect(harness.saveActivities).toHaveBeenCalledTimes(1);
    expect(harness.bulkAssign).not.toHaveBeenCalled();
  });

  it("keeps a failed category pick staged so Save can retry it", async () => {
    harness.bulkAssign.mockRejectedValueOnce(new Error("conflict"));
    renderGrid([activity()]);
    edit("a1", { categoryId: "rent" });
    await save();

    expect(rows()[0].categoryId).toBe("rent");
    expect(harness.toolbar.hasUnsavedChanges).toBe(true);

    await save();
    expect(harness.bulkAssign).toHaveBeenCalledTimes(2);
    expect(harness.toolbar.hasUnsavedChanges).toBe(false);
  });

  it("restores the saved rows on Cancel even when the data does not change", () => {
    const items = [activity(), activity({ id: "a2", notes: "second" })];
    renderGrid(items);
    edit("a1", { amount: "99" });
    act(() => {
      harness.options.onRowsDelete?.([rows()[1]], [1]);
    });
    expect(rows()).toHaveLength(1);

    act(() => harness.toolbar.onCancel());

    expect(rows().map((row) => [row.id, row.amount])).toEqual([
      ["a1", "25"],
      ["a2", "25"],
    ]);
    expect(harness.toolbar.hasUnsavedChanges).toBe(false);
  });
});
