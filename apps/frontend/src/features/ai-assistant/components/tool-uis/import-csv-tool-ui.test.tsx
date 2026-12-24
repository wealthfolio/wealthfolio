import { act, fireEvent, render, screen, waitFor } from "@/test/render";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

type MarkToolResult = (resultPatch: Record<string, unknown>) => Promise<boolean>;

const mocks = vi.hoisted(() => ({
  updateToolResult: vi.fn(),
  streaming: false,
  submitted: false,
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
      status: "ready",
      error: null,
      drafts: [],
      filteredDrafts: [],
      stats: { valid: 1, warning: 0, errors: 0, duplicates: 0, toImport: 1 },
      filter: "all",
      setFilter: vi.fn(),
      accountId: "usd-account",
      setAccountId: vi.fn(),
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
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("can't import while its message is still streaming", () => {
    mocks.streaming = true;
    renderCard();
    expect(screen.getByRole("button", { name: "Import 1 activity" })).toBeDisabled();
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
