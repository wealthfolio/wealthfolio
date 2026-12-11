import { fireEvent, render, screen, within } from "@/test/render";
import { FormattingProvider } from "@wealthfolio/ui";
import i18n from "i18next";
import { useState } from "react";
import { beforeAll, describe, expect, it, vi } from "vitest";

import type { DraftActivity } from "../context";
import { CASH_TRANSACTION_IMPORT_PROFILE } from "../utils/activity-import-profile";
import { validateDraft } from "../utils/draft-utils";
import { ImportReviewList, ImportReviewPhoneFilter } from "./import-review-list";
import {
  countReviewPhoneFilters,
  countReviewReady,
  filterReviewDraftsForPhone,
} from "./import-review-list-utils";

vi.mock("@/adapters", () => ({ searchTicker: vi.fn() }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: [{ id: "acc-1", name: "Brokerage", currency: "USD" }] }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/components/ticker-avatar", () => ({ TickerAvatar: () => null }));
// Stands in for the symbol search: one result without a currency, and Clear.
vi.mock("@/components/ticker-search", () => ({
  default: ({
    onSelectResult,
    onClear,
  }: {
    onSelectResult: (symbol: string, result?: unknown) => void;
    onClear?: () => void;
  }) => (
    <>
      <button
        type="button"
        onClick={() => onSelectResult("XYZ", { symbol: "XYZ", exchange: "", score: 0 })}
      >
        Pick XYZ
      </button>
      {onClear && (
        <button type="button" onClick={onClear}>
          Clear symbol
        </button>
      )}
    </>
  ),
}));
// jsdom has no layout; render every card.
vi.mock("@tanstack/react-virtual", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tanstack/react-virtual")>()),
  useVirtualizer: ({ count }: { count: number }) => ({
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        start: index * 104,
        end: (index + 1) * 104,
        size: 104,
        lane: 0,
      })),
    getTotalSize: () => count * 104,
    measureElement: () => undefined,
  }),
}));

beforeAll(() => {
  // The editor's floating sheet header measures itself.
  globalThis.ResizeObserver ??= class {
    observe = vi.fn();
    unobserve = vi.fn();
    disconnect = vi.fn();
  } as unknown as typeof ResizeObserver;
  // The currency picker scrolls its chosen item into view.
  Element.prototype.scrollIntoView ??= vi.fn();
});

function makeDraft(
  rowIndex: number,
  fields: Partial<DraftActivity>,
  extra: Partial<DraftActivity> = {},
): DraftActivity {
  const input = {
    activityDate: "2025-03-05T00:00:00.000Z",
    activityType: "BUY",
    symbol: "AAPL",
    quantity: "2",
    unitPrice: "100",
    currency: "USD",
    accountId: "acc-1",
    ...fields,
  };
  return {
    ...input,
    ...validateDraft(input),
    rowIndex,
    rawRow: ["2025-03-05", "BUY", input.symbol ?? "", String(input.quantity ?? "")],
    isEdited: false,
    ...extra,
  };
}

const errorDraft = makeDraft(4, { quantity: "" });
const duplicateDraft = makeDraft(
  7,
  { symbol: "MSFT" },
  { status: "duplicate", duplicateOfLineNumber: 3 },
);
const validDraft = makeDraft(9, { symbol: "VTI" });

function Harness(props: Partial<Parameters<typeof ImportReviewList>[0]>) {
  const [selectedRows, setSelectedRows] = useState<number[]>([]);
  return (
    <ImportReviewList
      drafts={[errorDraft, duplicateDraft, validDraft]}
      selectedRows={selectedRows}
      onSelectionChange={setSelectedRows}
      onDraftUpdate={vi.fn()}
      {...props}
    />
  );
}

describe("ImportReviewList", () => {
  it("writes each row's reason and file line on its card", () => {
    render(<Harness />);

    expect(screen.getByText("Quantity must be greater than 0")).toBeInTheDocument();
    expect(screen.getByText("Duplicate of line 3 in this import batch")).toBeInTheDocument();
    expect(
      screen.getByText(i18n.t("activity:import.phone.review.line", { line: 5 })),
    ).toBeInTheDocument();
    // A valid row carries no reason line.
    const validCard = screen.getByText("VTI").closest("[data-slot=card]") as HTMLElement;
    expect(within(validCard).queryByText(/Duplicate|must be/)).not.toBeInTheDocument();
  });

  it("titles a bank row by its payee, else its statement text, and counts one share as one", () => {
    const cash = (rowIndex: number, fields: Partial<DraftActivity>) =>
      makeDraft(rowIndex, {
        activityType: "WITHDRAWAL",
        symbol: undefined,
        quantity: undefined,
        unitPrice: undefined,
        amount: "4.75",
        ...fields,
      });
    render(
      <Harness
        drafts={[
          cash(1, { payee: "Corner Cafe", description: "CARD 1234 CAFE" }),
          cash(2, { description: "ATM WITHDRAWAL 4411" }),
          cash(3, {}),
          makeDraft(4, { symbol: "KO", quantity: "1" }),
        ]}
        importProfile={CASH_TRANSACTION_IMPORT_PROFILE}
      />,
    );

    expect(screen.getByText("Corner Cafe")).toBeInTheDocument();
    expect(screen.queryByText("CARD 1234 CAFE")).not.toBeInTheDocument();
    expect(screen.getByText("ATM WITHDRAWAL 4411")).toBeInTheDocument();
    expect(screen.getByText(i18n.t("activity:table.cash"))).toBeInTheDocument();
    expect(screen.getByText("1 share")).toBeInTheDocument();
  });

  it("leaves out the rows picked in select mode", () => {
    const onBulkSkip = vi.fn();
    render(<Harness onBulkSkip={onBulkSkip} />);

    fireEvent.click(screen.getByRole("button", { name: i18n.t("common:select") }));
    const rowBoxes = screen.getAllByRole("checkbox", {
      name: i18n.t("activity:import.columns.selectRow"),
    });
    fireEvent.click(rowBoxes[0]);
    fireEvent.click(rowBoxes[2]);
    expect(
      screen.getByText(i18n.t("activity:import.reviewToolbar.rowsSelected", { count: 2 })),
    ).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: i18n.t("activity:import.phone.review.leaveOut") }),
    );
    expect(onBulkSkip).toHaveBeenCalledWith([4, 9]);
    // The action ends select mode.
    expect(screen.getByRole("button", { name: i18n.t("common:select") })).toBeInTheDocument();
  });

  it("offers Import anyway only when a duplicate is selected", () => {
    const onBulkForceImport = vi.fn();
    render(<Harness onBulkSkip={vi.fn()} onBulkForceImport={onBulkForceImport} />);
    const importAnyway = i18n.t("activity:import.reviewToolbar.importAnyway");

    fireEvent.click(screen.getByRole("button", { name: i18n.t("common:select") }));
    const rowBoxes = screen.getAllByRole("checkbox", {
      name: i18n.t("activity:import.columns.selectRow"),
    });
    fireEvent.click(rowBoxes[0]);
    expect(screen.queryByRole("button", { name: importAnyway })).not.toBeInTheDocument();

    fireEvent.click(rowBoxes[1]);
    fireEvent.click(screen.getByRole("button", { name: importAnyway }));
    expect(onBulkForceImport).toHaveBeenCalledWith([4, 7]);
  });

  it("saves the editor's changes through the grid's draft update", async () => {
    const onDraftUpdate = vi.fn();
    render(<Harness onDraftUpdate={onDraftUpdate} onBulkSkip={vi.fn()} />);

    fireEvent.click(screen.getByText("AAPL"));
    const dialog = await screen.findByRole("dialog");
    // The field's own error sits next to it until the value changes.
    expect(within(dialog).getByText("Quantity must be greater than 0")).toBeInTheDocument();
    expect(within(dialog).getByText("2025-03-05, BUY, AAPL,")).toBeInTheDocument();

    fireEvent.change(within(dialog).getByLabelText("Quantity"), { target: { value: "10" } });
    expect(within(dialog).queryByText("Quantity must be greater than 0")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: i18n.t("common:save") }));

    expect(onDraftUpdate).toHaveBeenCalledWith(4, { quantity: "10" });
  });

  it("shows the row's date, which drafts hold as an ISO timestamp", async () => {
    render(<Harness onDraftUpdate={vi.fn()} onBulkSkip={vi.fn()} />);

    fireEvent.click(screen.getByText("AAPL"));
    const dialog = await screen.findByRole("dialog");
    const local = new Date("2025-03-05T00:00:00.000Z");
    const year = within(dialog).getByRole("spinbutton", { name: /year/i });
    expect(year).toHaveAttribute("aria-valuenow", String(local.getFullYear()));
    const day = within(dialog).getByRole("spinbutton", { name: /day/i });
    expect(day).toHaveAttribute("aria-valuenow", String(local.getDate()));
  });

  it("reads a number the way the app's locale writes it, and saves the exact decimal", async () => {
    const onDraftUpdate = vi.fn();
    render(<Harness onDraftUpdate={onDraftUpdate} onBulkSkip={vi.fn()} />, {
      wrapper: ({ children }) => <FormattingProvider locale="de-DE">{children}</FormattingProvider>,
    });

    fireEvent.click(screen.getByText("VTI"));
    const dialog = await screen.findByRole("dialog");
    const quantity = within(dialog).getByLabelText("Quantity");
    const save = within(dialog).getByRole("button", { name: i18n.t("common:save") });

    // Text that isn't a number holds Save back instead of being saved as it is
    fireEvent.change(quantity, { target: { value: "12,5x" } });
    expect(quantity).toHaveAttribute("aria-invalid", "true");
    expect(save).toBeDisabled();

    fireEvent.change(quantity, { target: { value: "12,5" } });
    expect(save).toBeEnabled();
    fireEvent.click(save);
    expect(onDraftUpdate).toHaveBeenCalledWith(9, { quantity: "12.5" });
  });

  it("shows and saves the date in the app's timezone, as the grid does", async () => {
    const onDraftUpdate = vi.fn();
    const draft = makeDraft(9, { symbol: "VTI", activityDate: "2025-03-05T12:00:00.000Z" });
    render(<Harness drafts={[draft]} onDraftUpdate={onDraftUpdate} />, {
      wrapper: ({ children }) => (
        <FormattingProvider locale="en-US" timezone="Pacific/Kiritimati">
          {children}
        </FormattingProvider>
      ),
    });

    fireEvent.click(screen.getByText("VTI"));
    const dialog = await screen.findByRole("dialog");
    // Noon UTC is 2:00 the next morning at UTC+14, whatever the device's own zone
    const day = within(dialog).getByRole("spinbutton", { name: /day/i });
    expect(day).toHaveAttribute("aria-valuenow", "6");
    const hour = within(dialog).getByRole("spinbutton", { name: /hour/i });
    expect(hour).toHaveAttribute("aria-valuenow", "2");

    // Moving the day keeps the wall time in that zone
    fireEvent.keyDown(day, { key: "ArrowUp" });
    fireEvent.click(within(dialog).getByRole("button", { name: i18n.t("common:save") }));
    const [, updates] = onDraftUpdate.mock.calls[0] as [number, { activityDate: Date }];
    expect(updates.activityDate.toISOString()).toBe("2025-03-06T12:00:00.000Z");
  });

  it("edits the payee and the statement text, as the grid does", async () => {
    const onDraftUpdate = vi.fn();
    const draft = makeDraft(9, {
      activityType: "WITHDRAWAL",
      symbol: undefined,
      quantity: undefined,
      unitPrice: undefined,
      amount: "40",
      payee: "Cafe",
      description: "CARD 1234 CAFE",
    });
    render(
      <Harness
        drafts={[draft]}
        onDraftUpdate={onDraftUpdate}
        importProfile={CASH_TRANSACTION_IMPORT_PROFILE}
      />,
    );

    fireEvent.click(screen.getByText("Cafe"));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByLabelText(i18n.t("activity:import.columns.payee")), {
      target: { value: "Corner Cafe" },
    });
    fireEvent.change(within(dialog).getByLabelText(i18n.t("activity:import.columns.description")), {
      target: { value: "Coffee" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: i18n.t("common:save") }));

    expect(onDraftUpdate).toHaveBeenCalledWith(9, { payee: "Corner Cafe", description: "Coffee" });
  });

  it("keeps a currency changed in the sheet when a symbol without one is picked", async () => {
    const onDraftUpdate = vi.fn();
    render(<Harness onDraftUpdate={onDraftUpdate} onBulkSkip={vi.fn()} />);

    fireEvent.click(screen.getByText("VTI"));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByLabelText(i18n.t("activity:import.columns.currency")));
    fireEvent.click(await screen.findByRole("option", { name: /CAD/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Pick XYZ" }));
    fireEvent.click(within(dialog).getByRole("button", { name: i18n.t("common:save") }));

    expect(onDraftUpdate).toHaveBeenCalledWith(
      9,
      expect.objectContaining({ symbol: "XYZ", currency: "CAD", currencySource: "manual" }),
    );
  });

  it("drops the resolved asset when the symbol is cleared", async () => {
    const onDraftUpdate = vi.fn();
    const draft = makeDraft(
      9,
      {
        activityType: "INTEREST",
        symbol: "VTI",
        quantity: undefined,
        unitPrice: undefined,
        amount: "5",
      },
      { assetId: "asset-vti" },
    );
    render(<Harness drafts={[draft]} onDraftUpdate={onDraftUpdate} />);

    fireEvent.click(screen.getByText("VTI"));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Clear symbol" }));
    fireEvent.click(within(dialog).getByRole("button", { name: i18n.t("common:save") }));

    const [, updates] = onDraftUpdate.mock.calls[0] as [number, Record<string, unknown>];
    // Set to undefined, not left out, so the draft update drops the old asset
    expect(updates).toEqual({ symbol: "", assetId: undefined });
    expect(Object.keys(updates)).toContain("assetId");
  });

  it("leaves out the edited row from the editor", async () => {
    const onBulkSkip = vi.fn();
    const onDraftUpdate = vi.fn();
    render(<Harness onDraftUpdate={onDraftUpdate} onBulkSkip={onBulkSkip} />);

    fireEvent.click(screen.getByText("AAPL"));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(
      within(dialog).getByRole("button", {
        name: i18n.t("activity:import.phone.review.leaveOutRow"),
      }),
    );

    expect(onBulkSkip).toHaveBeenCalledWith([4]);
    expect(onDraftUpdate).not.toHaveBeenCalled();
  });
});

describe("phone review filter", () => {
  const skipped = makeDraft(11, {}, { status: "skipped", skipReason: "Skipped" });
  const drafts = [errorDraft, duplicateDraft, validDraft, skipped];

  it("counts as ready the rows the import adds, duplicates only when imported anyway", () => {
    const forced = makeDraft(12, { symbol: "NVDA" }, { status: "duplicate", forceImport: true });
    expect(countReviewReady([...drafts, forced])).toEqual({ ready: 2, toFix: 1 });
  });

  it("counts rows to fix, duplicates and all rows, with left-out rows only in All", () => {
    expect(countReviewPhoneFilters(drafts)).toEqual({
      fix: 1,
      errors: 1,
      duplicates: 1,
      all: 4,
    });
    expect(filterReviewDraftsForPhone(drafts, "fix")).toEqual([errorDraft]);
    expect(filterReviewDraftsForPhone(drafts, "duplicates")).toEqual([duplicateDraft]);
    expect(filterReviewDraftsForPhone(drafts, "all")).toEqual(drafts);
  });

  it("shows each segment's count and reports the one chosen", () => {
    const onValueChange = vi.fn();
    render(
      <ImportReviewPhoneFilter
        value="fix"
        counts={countReviewPhoneFilters(drafts)}
        onValueChange={onValueChange}
      />,
    );

    const toFix = screen.getByRole("button", { pressed: true });
    expect(toFix).toHaveTextContent(`${i18n.t("activity:import.phone.review.filterToFix")} 1`);
    const all = screen.getByRole("button", {
      name: `${i18n.t("activity:date_list.filter_all")} 4`,
    });
    fireEvent.click(all);
    expect(onValueChange).toHaveBeenCalledWith("all");
  });
});
