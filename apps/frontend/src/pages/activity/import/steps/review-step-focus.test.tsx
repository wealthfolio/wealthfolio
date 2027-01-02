import { act, render } from "@/test/render";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ReviewFocusContext, type ReviewFocusRequest } from "../components/review-focus";
import type { DraftActivity } from "../context";
import { ReviewStep } from "./review-step";

const { useImportContextMock, gridProps, listProps } = vi.hoisted(() => ({
  useImportContextMock: vi.fn(),
  gridProps: vi.fn(),
  listProps: vi.fn(),
}));

vi.mock("../context", () => ({
  useImportContext: useImportContextMock,
  bulkForceImportDrafts: vi.fn(),
  bulkSetCurrency: vi.fn(),
  bulkSkipDrafts: vi.fn(),
  bulkUnskipDrafts: vi.fn(),
  updateDraft: vi.fn(),
}));
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts: [] }) }));
vi.mock("../components/import-review-grid", () => ({
  ImportReviewGrid: (props: { drafts: DraftActivity[] }) => {
    gridProps(props);
    return null;
  },
}));
vi.mock("../components/import-review-list", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../components/import-review-list")>()),
  ImportReviewList: (props: { drafts: DraftActivity[] }) => {
    listProps(props);
    return null;
  },
}));

function draft(rowIndex: number, status: DraftActivity["status"]): DraftActivity {
  return {
    rowIndex,
    rawRow: [],
    activityDate: "2025-01-01",
    activityType: "DEPOSIT",
    amount: "10",
    currency: "USD",
    accountId: "acc-1",
    status,
    errors: status === "error" ? { amount: ["Amount is required"] } : {},
    warnings: {},
    isEdited: false,
  };
}

const drafts = [draft(0, "valid"), draft(1, "error"), draft(2, "duplicate")];
const fieldMappings = { date: "Date" };

function renderStep(request: ReviewFocusRequest | null) {
  return render(
    <ReviewFocusContext.Provider value={request}>
      <ReviewStep fieldMappings={fieldMappings} />
    </ReviewFocusContext.Provider>,
  );
}

const lastDrafts = (mock: ReturnType<typeof vi.fn>) =>
  (mock.mock.calls.at(-1)?.[0] as { drafts: DraftActivity[] }).drafts.map((d) => d.rowIndex);

describe("ReviewStep after a blocked Continue", () => {
  const initialWidth = window.innerWidth;
  const initialScrollIntoView = Element.prototype.scrollIntoView;

  beforeEach(() => {
    gridProps.mockReset();
    listProps.mockReset();
    useImportContextMock.mockReturnValue({
      dispatch: vi.fn(),
      validateDrafts: vi.fn(),
      state: {
        parsedRows: [["row"]],
        headers: ["Date"],
        draftActivities: drafts,
        parseConfig: { decimalSeparator: ".", thousandsSeparator: "," },
        isValidating: false,
        validationError: null,
        lastValidatedRevision: 1,
        draftRevision: 1,
        accountId: "acc-1",
      },
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    window.innerWidth = initialWidth;
    Element.prototype.scrollIntoView = initialScrollIntoView;
  });

  it("filters the desktop grid to the rows with errors", () => {
    const { rerender } = renderStep(null);
    expect(lastDrafts(gridProps)).toEqual([0, 1, 2]);

    rerender(
      <ReviewFocusContext.Provider value={{ nonce: 1 }}>
        <ReviewStep fieldMappings={fieldMappings} />
      </ReviewFocusContext.Provider>,
    );
    expect(lastDrafts(gridProps)).toEqual([1]);
  });

  it("clears desktop filters that would hide the rows with errors", async () => {
    const withdrawal = { ...draft(1, "error"), activityType: "WITHDRAWAL" };
    const context = useImportContextMock() as { state: object };
    useImportContextMock.mockReturnValue({
      ...context,
      state: { ...context.state, draftActivities: [draft(0, "valid"), withdrawal] },
    });
    // The filter's option list needs these, which jsdom lacks
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
    Element.prototype.scrollIntoView = vi.fn();
    const user = userEvent.setup();
    const { rerender, getByRole, findByRole } = renderStep(null);
    // The user narrows the grid to deposits, which hides the withdrawal that has the error
    await user.click(getByRole("button", { name: /^Type/ }));
    await user.click(await findByRole("option", { name: /^DEPOSIT/ }));
    expect(lastDrafts(gridProps)).toEqual([0]);

    rerender(
      <ReviewFocusContext.Provider value={{ nonce: 1 }}>
        <ReviewStep fieldMappings={fieldMappings} />
      </ReviewFocusContext.Provider>,
    );
    expect(lastDrafts(gridProps)).toEqual([1]);
  });

  it("switches a phone to To fix and scrolls to the first card", () => {
    window.innerWidth = 375;
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;

    const { rerender, getByRole } = renderStep(null);
    // Opens on To fix while rows need fixing; the user moves to All.
    expect(lastDrafts(listProps)).toEqual([1]);
    act(() => getByRole("button", { name: /^All/ }).click());
    expect(lastDrafts(listProps)).toEqual([0, 1, 2]);
    expect(scrollIntoView).not.toHaveBeenCalled();

    rerender(
      <ReviewFocusContext.Provider value={{ nonce: 1 }}>
        <ReviewStep fieldMappings={fieldMappings} />
      </ReviewFocusContext.Provider>,
    );
    expect(lastDrafts(listProps)).toEqual([1]);
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(gridProps).not.toHaveBeenCalled();
  });
});

describe("ReviewStep's desktop summary", () => {
  const forced = { ...draft(3, "duplicate"), forceImport: true };
  const DUPLICATES_NOTE = /Duplicates won't be imported unless/;
  const renderRows = (draftActivities: DraftActivity[]) => {
    useImportContextMock.mockReturnValue({
      dispatch: vi.fn(),
      validateDrafts: vi.fn(),
      state: {
        parsedRows: [["row"]],
        headers: ["Date"],
        draftActivities,
        parseConfig: { decimalSeparator: ".", thousandsSeparator: "," },
        isValidating: false,
        validationError: null,
        lastValidatedRevision: 1,
        draftRevision: 1,
        accountId: "acc-1",
      },
    });
    return renderStep(null).getByRole("alert");
  };

  it("counts duplicates as imported only when marked to import anyway", () => {
    const alert = renderRows([
      draft(0, "valid"),
      draft(1, "warning"),
      draft(2, "duplicate"),
      forced,
    ]);
    expect(alert).toHaveTextContent("3 of 4 activities will be imported");
    expect(alert).toHaveTextContent(DUPLICATES_NOTE);
  });

  it("leaves duplicates out of the rows ready to import next to errors", () => {
    const alert = renderRows([draft(0, "valid"), draft(1, "error"), draft(2, "duplicate")]);
    expect(alert).toHaveTextContent("1 of 3 rows are valid and ready to import");
    expect(alert).toHaveTextContent(DUPLICATES_NOTE);
  });

  it("says all rows are importable when none is left out", () => {
    const alert = renderRows([draft(0, "valid"), draft(1, "warning"), forced]);
    expect(alert).toHaveTextContent("All 3 activities are importable");
    expect(alert).not.toHaveTextContent(DUPLICATES_NOTE);
  });
});
