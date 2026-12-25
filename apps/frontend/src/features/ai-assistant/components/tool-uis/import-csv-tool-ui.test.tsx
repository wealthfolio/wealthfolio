import { act, fireEvent, render, screen, waitFor, within } from "@/test/render";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

type MarkToolResult = (resultPatch: Record<string, unknown>) => Promise<boolean>;

const mocks = vi.hoisted(() => ({
  updateToolResult: vi.fn(),
  streaming: false,
  submitted: false,
  status: "ready",
  fileAccounts: [{ reference: "", count: 1 }],
  accountChoices: { "": "usd-account" } as Record<string, string>,
  chooseAccounts: vi.fn(),
  changeAccounts: vi.fn(),
  markToolResult: undefined as MarkToolResult | undefined,
}));
const toolUi = vi.hoisted(() => ({
  render: undefined as ((props: Record<string, unknown>) => ReactNode) | undefined,
}));
vi.mock("@/adapters", () => ({ updateToolResult: mocks.updateToolResult }));
vi.mock("@assistant-ui/react", () => ({
  makeAssistantToolUI: (config: { render: typeof toolUi.render }) => {
    toolUi.render = config.render;
    return () => null;
  },
  useAuiState: <T,>(selector: (state: unknown) => T) =>
    selector({
      optional: { message: { status: { type: mocks.streaming ? "running" : "complete" } } },
    }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("../../hooks/use-runtime-context", () => ({
  useRuntimeContext: () => ({ currentThreadId: "thread" }),
}));
vi.mock("./chat-review-grid", () => ({ ChatReviewGrid: () => null }));
vi.mock("./mapping-badge-strip", () => ({ MappingBadgeStrip: () => null }));
// The session's import is tested with the session; here it only reports.
vi.mock("../../hooks/use-chat-import-session", () => ({
  useChatImportSession: ({ markToolResult }: { markToolResult?: MarkToolResult }) => {
    mocks.markToolResult = markToolResult;
    return {
      status: mocks.status,
      error: null,
      drafts: [],
      filteredDrafts: [],
      stats: { valid: 1, warning: 0, errors: 0, duplicates: 0, toImport: 1 },
      filter: "all",
      setFilter: vi.fn(),
      fileAccounts: mocks.fileAccounts,
      accountChoices: mocks.accountChoices,
      chooseAccounts: mocks.chooseAccounts,
      changeAccounts: mocks.changeAccounts,
      keepAccounts: vi.fn(),
      importProfile: {},
      submitted: mocks.submitted,
      importedCount: 1,
      canConfirm: true,
      isSubmitting: false,
      bulkSkip: vi.fn(),
      bulkUnskip: vi.fn(),
      bulkForceImport: vi.fn(),
      bulkSetAccount: vi.fn(),
      editDraft: vi.fn(),
      revalidate: vi.fn(),
      confirm: vi.fn(),
    };
  },
}));
const accounts = [
  { id: "usd-account", name: "USD account", currency: "USD", accountType: "CASH" },
  { id: "tfsa", name: "TFSA", currency: "USD", accountType: "SECURITIES" },
];
vi.mock("@/hooks/use-accounts", () => ({ useAccounts: () => ({ accounts }) }));
vi.mock("@/hooks/use-platform", () => ({ useIsMobileViewport: () => false }));
vi.mock("@/components/account-selector", () => ({
  AccountSelector: ({
    selectedAccount,
    setSelectedAccount,
  }: {
    selectedAccount?: { name: string };
    setSelectedAccount: (account: (typeof accounts)[number]) => void;
  }) => (
    <button onClick={() => setSelectedAccount(accounts[1])}>
      {selectedAccount?.name ?? "Choose account"}
    </button>
  ),
}));
import "./import-csv-tool-ui";

const NOT_UPDATED = "Saved, but this chat couldn't be updated.";

let callCount = 0;

/** Renders the card for a tool call that ran in this page session. */
function renderCard() {
  callCount += 1;
  const toolCallId = `call-${callCount}`;
  const args = { csvContent: "date,amount\n2026-01-02,10" };
  const result = {
    appliedMapping: { fieldMappings: {}, activityMappings: {}, symbolMappings: {} },
    totalRows: 1,
    availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
  };
  const card = (status: string) => (
    <MemoryRouter>
      {toolUi.render?.({ toolCallId, args, result, status: { type: status } })}
    </MemoryRouter>
  );
  const view = render(card("running"));
  view.rerender(card("complete"));
  return { toolCallId, rerender: () => view.rerender(card("complete")) };
}

describe("the CSV import card", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.streaming = false;
    mocks.submitted = false;
    mocks.status = "ready";
    mocks.fileAccounts = [{ reference: "", count: 1 }];
    mocks.accountChoices = { "": "usd-account" };
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("can't import while its message is still streaming", () => {
    mocks.streaming = true;
    renderCard();
    expect(screen.getByRole("button", { name: "Import 1 activity" })).toBeDisabled();
  });

  it("shows where the rows go, and changes it", () => {
    renderCard();
    expect(screen.getByText("USD account")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Change accounts" }));
    expect(mocks.changeAccounts).toHaveBeenCalledTimes(1);
  });

  describe("choosing accounts", () => {
    beforeEach(() => {
      mocks.status = "accounts";
      mocks.fileAccounts = [
        { reference: "10000001", count: 2 },
        { reference: "10000002", count: 1 },
      ];
      mocks.accountChoices = { "10000001": "usd-account" };
    });

    it("continues once every account in the file has a choice", () => {
      renderCard();
      const next = screen.getByRole("button", { name: "Continue" });
      expect(next).toBeDisabled();
      expect(screen.queryByRole("button", { name: /^Import/ })).not.toBeInTheDocument();

      const row = screen.getAllByTestId("account-assignment-row")[2];
      expect(row).toHaveTextContent("10000002");
      fireEvent.click(within(row).getByRole("button", { name: "Choose account" }));
      fireEvent.click(next);
      expect(mocks.chooseAccounts).toHaveBeenLastCalledWith({
        "10000001": "usd-account",
        "10000002": "tfsa",
      });

      fireEvent.click(within(row).getByRole("button", { name: "Don't import" }));
      fireEvent.click(next);
      expect(mocks.chooseAccounts).toHaveBeenLastCalledWith({
        "10000001": "usd-account",
        "10000002": "__dont_import__",
      });
    });

    it("puts every row in one account", () => {
      renderCard();
      const [all] = screen.getAllByTestId("account-assignment-row");
      fireEvent.click(within(all).getByRole("button", { name: "Choose account" }));
      fireEvent.click(screen.getByRole("button", { name: "Continue" }));
      expect(mocks.chooseAccounts).toHaveBeenCalledWith({ "10000001": "tfsa", "10000002": "tfsa" });
    });
  });

  it("retries only the chat update when the import landed but the chat wasn't updated", async () => {
    const card = renderCard();
    expect(screen.getByRole("button", { name: "Import 1 activity" })).toBeEnabled();

    // The session imports, then marks through the card.
    mocks.updateToolResult.mockRejectedValueOnce(new Error("not stored"));
    await act(async () => {
      await mocks.markToolResult?.({ submitted: true, importedCount: 1, importRunId: "run-1" });
    });
    mocks.submitted = true;
    card.rerender();
    expect(await screen.findByText(NOT_UPDATED)).toBeInTheDocument();

    mocks.updateToolResult.mockResolvedValueOnce(undefined);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByText(NOT_UPDATED)).not.toBeInTheDocument());
    expect(mocks.updateToolResult).toHaveBeenCalledTimes(2);
    expect(mocks.updateToolResult.mock.calls[1][0]).toEqual({
      threadId: "thread",
      toolCallId: card.toolCallId,
      resultPatch: { submitted: true, importedCount: 1, importRunId: "run-1" },
    });
  });
});
