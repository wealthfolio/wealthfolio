import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { Table, TableBody, TooltipProvider } from "@wealthfolio/ui";
import { useState, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { toRowVM } from "../lib/transactions-helpers";
import type { CashActivity } from "../types/cash-activity";
import { TransactionCard } from "./transaction-card";
import { TransactionRow } from "./transaction-row";
import { TransactionsBulkBar } from "./transactions-bulk-bar";

vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  usePlatform: () => ({ isIOS: false, isMobile: false }),
}));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: () => ({ data: null, isLoading: false }),
}));
vi.mock("../hooks/use-spending-events", () => ({
  useSpendingEvents: () => ({ data: [], isLoading: false }),
  useEventTypes: () => ({ data: [], isLoading: false }),
  useEventSpendingSummaries: () => ({ data: [], isLoading: false }),
}));
vi.mock("./event-dialog-provider", () => ({
  useEventDialog: () => ({ openEventDialog: vi.fn(), openEventTypeDialog: vi.fn() }),
}));
vi.mock("../adapters/subscriptions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../adapters/subscriptions")>()),
  getSubscriptions: () => Promise.resolve([]),
}));
vi.mock("../adapters/payees", () => ({
  listPayees: () =>
    Promise.resolve([
      { id: "p-cafe", name: "Corner Cafe", mergedIds: [] },
      { id: "p-arabic", name: "مخبز الزاوية", mergedIds: [] },
    ]),
}));
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

function activity(overrides: Partial<CashActivity> = {}): CashActivity {
  return {
    id: "a1",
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
    description: "SQ *CORNER 3021",
    notes: "Lunch",
    status: "POSTED",
    createdAt: "2026-06-06T19:45:00.000Z",
    updatedAt: "2026-06-06T19:45:00.000Z",
    ...overrides,
  } as CashActivity;
}

const onSetPayee = vi.fn();
const onResumePayee = vi.fn();
const shared = {
  account: undefined,
  event: null,
  eventTypeColor: null,
  appTimezone: "UTC",
  isSelected: false,
  showAccount: false,
  onToggleSelect: vi.fn(),
  onAssignCategory: vi.fn(),
  onClearCategory: vi.fn(),
  onSetEvent: vi.fn(),
  onSetPayee,
  onResumePayee,
  onMarkReimbursement: vi.fn(),
  onEditSplits: vi.fn(),
  onEdit: vi.fn(),
  onDuplicate: vi.fn(),
  onDelete: vi.fn(),
};

function Providers({ children }: { children: ReactNode }) {
  const [client] = useState(() => new QueryClient());
  return (
    <QueryClientProvider client={client}>
      <TooltipProvider>{children}</TooltipProvider>
    </QueryClientProvider>
  );
}

function renderRow(item: CashActivity, display: { showBankDescription?: boolean } = {}) {
  render(
    <Table>
      <TableBody>
        <TransactionRow row={toRowVM(item, new Map())} {...shared} {...display} />
      </TableBody>
    </Table>,
    { wrapper: Providers },
  );
}

function renderCard(item: CashActivity, display: { showBankDescription?: boolean } = {}) {
  render(
    <TransactionCard
      row={toRowVM(item, new Map())}
      selectionMode={false}
      {...shared}
      {...display}
    />,
    { wrapper: Providers },
  );
}

const search = () => screen.findByPlaceholderText("Search or add a payee");

beforeEach(() => vi.clearAllMocks());

describe("the payee of a table row", () => {
  const renderItem = renderRow;

  it("comes first, and opens the list to change it without opening the transaction", async () => {
    const user = userEvent.setup();
    renderItem(activity({ payee: { id: "p-cafe", name: "Corner Cafe" }, payeeByHand: true }));
    expect(screen.getByText(/SQ \*CORNER 3021/)).toBeInTheDocument();
    expect(screen.getByText(/Lunch/)).toBeInTheDocument();

    const change = screen.getByRole("button", { name: "Change payee: Corner Cafe" });
    await user.click(change);
    await user.click(await screen.findByText("مخبز الزاوية"));
    expect(onSetPayee).toHaveBeenLastCalledWith(["a1"], { id: "p-arabic" });

    await user.click(change);
    await user.click(await screen.findByText("No payee"));
    expect(onSetPayee).toHaveBeenLastCalledWith(["a1"], null);

    await user.click(change);
    await user.click(await screen.findByText("Reset to automatic"));
    expect(onResumePayee).toHaveBeenCalledExactlyOnceWith(["a1"]);
    expect(shared.onEdit).not.toHaveBeenCalled();
  });

  it("can be added while typing, unless a payee already has the name", async () => {
    const user = userEvent.setup();
    renderItem(activity());
    await user.click(screen.getByRole("button", { name: "Set payee" }));
    await user.type(await search(), "  corner   CAFE ");
    expect(await screen.findByText("Corner Cafe")).toBeInTheDocument();
    expect(screen.queryByText(/^Add "/)).not.toBeInTheDocument();

    // A name of signs only finds nothing, and can still be added.
    await user.clear(await search());
    await user.type(await search(), "﴿﴾");
    expect(await screen.findByText('Add "﴿﴾"')).toBeInTheDocument();

    await user.clear(await search());
    await user.type(await search(), "New Dentist");
    await user.click(await screen.findByText('Add "New Dentist"'));
    expect(onSetPayee).toHaveBeenCalledExactlyOnceWith(["a1"], { name: "New Dentist" });
    await waitFor(() =>
      expect(screen.queryByPlaceholderText("Search or add a payee")).not.toBeInTheDocument(),
    );
  });

  it("offers the name its bank text gives, and no reset while untouched", async () => {
    const user = userEvent.setup();
    renderItem(activity({ suggestedPayeeName: "Corner" }));
    await user.click(screen.getByRole("button", { name: "Set payee" }));
    await search();
    expect(screen.queryByText("Reset to automatic")).not.toBeInTheDocument();
    await user.click(await screen.findByText('Add "Corner"'));
    expect(onSetPayee).toHaveBeenCalledExactlyOnceWith(["a1"], { name: "Corner" });
  });

  it("lists first the payee that already has the suggested name", async () => {
    const user = userEvent.setup();
    // The backend gives the name as the payee that has it writes it.
    renderItem(activity({ suggestedPayeeName: "مخبز الزاوية" }));
    await user.click(screen.getByRole("button", { name: "Set payee" }));
    await search();
    const options = await screen.findAllByRole("option");
    expect(options[0]).toHaveTextContent("مخبز الزاوية");
    expect(screen.queryByText(/^Add "/)).not.toBeInTheDocument();
  });
});

describe("a phone row", () => {
  it("opens the transaction when its payee is tapped", async () => {
    const user = userEvent.setup();
    renderCard(activity({ payee: { id: "p-cafe", name: "Corner Cafe" } }));
    await user.click(screen.getByText("Corner Cafe"));
    expect(shared.onEdit).toHaveBeenCalledOnce();
  });

  it("changes the category without opening the transaction", async () => {
    const user = userEvent.setup();
    renderCard(activity());
    await user.click(screen.getByRole("button", { name: "Assign category" }));
    expect(shared.onEdit).not.toHaveBeenCalled();
  });

  it("is selected, not opened, while selecting, wherever it is tapped", async () => {
    const user = userEvent.setup();
    render(
      <TransactionCard row={toRowVM(activity(), new Map())} {...shared} selectionMode={true} />,
      { wrapper: Providers },
    );
    await user.click(screen.getByText(/SQ \*CORNER 3021/));
    // The category is no control now, so it selects like the rest of the row.
    expect(screen.queryByRole("button", { name: "Assign category" })).toBeNull();
    await user.click(screen.getByText("Categorize"));
    expect(shared.onToggleSelect.mock.calls).toEqual([["a1"], ["a1"]]);
  });

  it("is selected once by its checkbox, not by the row behind it too", async () => {
    const user = userEvent.setup();
    render(
      <TransactionCard row={toRowVM(activity(), new Map())} {...shared} selectionMode={true} />,
      { wrapper: Providers },
    );
    await user.click(screen.getByRole("checkbox"));
    expect(shared.onToggleSelect).toHaveBeenCalledExactlyOnceWith("a1");
    expect(shared.onEdit).not.toHaveBeenCalled();
  });

  describe("held", () => {
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());
    const touch = { pointerType: "touch", isPrimary: true, clientX: 50, clientY: 50 };

    it("shows its actions and does not open when the finger lifts", () => {
      renderCard(activity());
      const title = screen.getByText(/SQ \*CORNER 3021/);
      fireEvent.pointerDown(title, touch);
      act(() => void vi.advanceTimersByTime(600));
      expect(screen.getByText("Duplicate")).toBeInTheDocument();
      fireEvent.pointerUp(title, touch);
      fireEvent.click(title);
      expect(shared.onEdit).not.toHaveBeenCalled();
    });

    it("can start selecting with the row", () => {
      const onStartSelecting = vi.fn();
      render(
        <TransactionCard
          row={toRowVM(activity(), new Map())}
          {...shared}
          selectionMode={false}
          onStartSelecting={onStartSelecting}
        />,
        { wrapper: Providers },
      );
      fireEvent.pointerDown(screen.getByText(/SQ \*CORNER 3021/), touch);
      act(() => void vi.advanceTimersByTime(600));
      fireEvent.click(screen.getByText("Select"));
      expect(onStartSelecting).toHaveBeenCalledExactlyOnceWith("a1");
    });

    it("scrolls instead once the finger moves", () => {
      renderCard(activity());
      const title = screen.getByText(/SQ \*CORNER 3021/);
      fireEvent.pointerDown(title, touch);
      fireEvent.pointerMove(title, { ...touch, clientY: 80 });
      act(() => void vi.advanceTimersByTime(600));
      expect(screen.queryByText("Duplicate")).not.toBeInTheDocument();
    });
  });
});

describe.each([
  ["row", renderRow],
  ["card", renderCard],
])("the texts of a transaction %s", (_layout, renderItem) => {
  it("leave out the payee of a transfer between the user's accounts", () => {
    renderItem(
      activity({
        activityType: "TRANSFER_OUT",
        cashFlowBucket: "neutral",
        transferLinkStatus: "linked",
        payee: { id: "p-cafe", name: "Corner Cafe" },
      }),
    );
    expect(screen.queryByText("Corner Cafe")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /payee/ })).not.toBeInTheDocument();
    expect(screen.getByText(/SQ \*CORNER 3021/)).toBeInTheDocument();
  });

  it("hides a description that only repeats the payee once trimmed", () => {
    renderItem(
      activity({
        payee: { id: "p-cafe", name: "Corner Cafe" },
        description: "  Corner Cafe ",
        notes: undefined,
      }),
    );
    expect(screen.getAllByText(/Corner Cafe/)).toHaveLength(1);
  });

  it("hides a description that differs from the payee only in capitals", () => {
    renderItem(
      activity({
        payee: { id: "p-cafe", name: "Corner Cafe" },
        description: "CORNER CAFE",
        notes: undefined,
      }),
    );
    expect(screen.queryByText("CORNER CAFE")).not.toBeInTheDocument();
  });

  it("keeps a note that differs when the description repeats the payee", () => {
    renderItem(
      activity({ payee: { id: "p-cafe", name: "Corner Cafe" }, description: "Corner Cafe" }),
    );
    expect(screen.getAllByText(/Corner Cafe/)).toHaveLength(1);
    expect(screen.getByText("Lunch")).toBeInTheDocument();
  });

  it("keeps a description that says more than the payee", () => {
    renderItem(
      activity({ payee: { id: "p-cafe", name: "Corner Cafe" }, description: "Corner Cafe #12" }),
    );
    expect(screen.getByText(/Corner Cafe #12/)).toBeInTheDocument();
  });

  it("keeps the description of a transfer whose hidden payee has the same name", () => {
    renderItem(
      activity({
        activityType: "TRANSFER_OUT",
        cashFlowBucket: "neutral",
        transferLinkStatus: "linked",
        payee: { id: "p-cafe", name: "Corner Cafe" },
        description: "Corner Cafe",
        notes: undefined,
      }),
    );
    expect(screen.queryByRole("button", { name: /payee/ })).not.toBeInTheDocument();
    expect(screen.getByText("Corner Cafe")).toBeInTheDocument();
  });

  it("lays out a name by its own direction, and shows no name the source gave", () => {
    renderItem(
      activity({
        payee: { id: "p-arabic", name: "مخبز الزاوية" },
        importedPayee: "SQ *CORNER",
      }),
    );
    expect(screen.getByText("مخبز الزاوية")).toHaveAttribute("dir", "auto");
    expect(screen.queryByText("SQ *CORNER")).not.toBeInTheDocument();
  });
});

it("changes the payee of the selection from the bulk bar", async () => {
  const user = userEvent.setup();
  render(
    <TransactionsBulkBar
      selectedCount={2}
      categoryScope="expense"
      onCategorize={vi.fn()}
      onTagEvent={vi.fn()}
      onSetPayee={onSetPayee}
      onResumePayee={onResumePayee}
      onDelete={vi.fn()}
      onClearSelection={vi.fn()}
    />,
    { wrapper: Providers },
  );
  const open = screen.getByRole("button", { name: "Set payee" });
  await user.click(open);
  await user.click(await screen.findByText("Corner Cafe"));
  await user.click(open);
  await user.click(await screen.findByText("No payee"));
  await user.click(open);
  await user.click(await screen.findByText("Reset to automatic"));
  expect(onSetPayee.mock.calls).toEqual([[{ id: "p-cafe" }], [null]]);
  expect(onResumePayee).toHaveBeenCalledOnce();
});

it("offers no reset in the bulk bar when no selected payee was set by hand", async () => {
  const user = userEvent.setup();
  render(
    <TransactionsBulkBar
      selectedCount={2}
      categoryScope="expense"
      onCategorize={vi.fn()}
      onTagEvent={vi.fn()}
      onSetPayee={onSetPayee}
      onDelete={vi.fn()}
      onClearSelection={vi.fn()}
    />,
    { wrapper: Providers },
  );
  await user.click(screen.getByRole("button", { name: "Set payee" }));
  expect(await screen.findByText("No payee")).toBeInTheDocument();
  expect(screen.queryByText("Reset to automatic")).not.toBeInTheDocument();
});

describe.each([
  ["row", renderRow],
  ["card", renderCard],
])("a transaction %s with the bank description hidden", (_layout, renderItem) => {
  const payee = { id: "p-cafe", name: "Corner Cafe" };
  const bankText = "SQ *CORNER 3021";

  it.each([
    ["a payee and a note", { payee, notes: "Lunch" }, ["Corner Cafe", "Lunch"]],
    ["a payee", { payee, notes: null }, ["Corner Cafe"]],
    ["a payee and a note that repeats it", { payee, notes: bankText }, ["Corner Cafe"]],
    ["a note", { notes: "Lunch" }, ["Lunch"]],
  ])("shows only %s", (_name, fields, shown) => {
    renderItem(activity(fields as Partial<CashActivity>), { showBankDescription: false });
    shown.forEach((text) => expect(screen.getByText(text)).toBeInTheDocument());
    expect(screen.queryByText(/SQ \*CORNER/)).not.toBeInTheDocument();
  });

  it.each([
    ["no payee or note", {}],
    // A linked transfer shows no payee, even if one is stored.
    [
      "a linked transfer without a note",
      { activityType: "TRANSFER_OUT", transferLinkStatus: "linked", payee },
    ],
  ])("still shows it for %s", (_name, fields) => {
    renderItem(activity({ notes: null, ...fields } as unknown as Partial<CashActivity>), {
      showBankDescription: false,
    });
    expect(screen.getByText(bankText)).toBeInTheDocument();
  });
});
