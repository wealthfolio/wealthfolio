import { render, screen, waitFor } from "@/test/render";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const adapter = vi.hoisted(() => ({
  saveActivities: vi.fn(),
  updateToolResult: vi.fn(),
}));
const toolUi = vi.hoisted(() => ({
  render: undefined as ((props: { result: unknown; toolCallId: string }) => ReactNode) | undefined,
}));
vi.mock("@/adapters", () => adapter);
vi.mock("@assistant-ui/react", () => ({
  makeAssistantToolUI: (config: { render: typeof toolUi.render }) => {
    toolUi.render = config.render;
    return () => null;
  },
  // Outside a streaming message.
  useAuiState: () => false,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("../../hooks/use-runtime-context", () => ({
  useRuntimeContext: () => ({ currentThreadId: "thread" }),
}));
import "./record-activities-tool-ui";

const NOT_UPDATED = "Saved, but this chat couldn't be updated.";

function row(rowIndex: number, amount: number) {
  return {
    rowIndex,
    draft: {
      activityType: "DEPOSIT",
      activityDate: "2026-04-01",
      accountId: "usd-account",
      amount,
      currency: "USD",
      priceSource: "none",
      pricingMode: "MARKET",
      isCustomAsset: false,
    },
    validation: { isValid: true, missingFields: [], errors: [] },
    errors: [],
    availableSubtypes: [],
  };
}

const result = {
  drafts: [row(0, 100), row(1, 200)],
  validation: { totalRows: 2, validRows: 2, errorRows: 0 },
  availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
};

/** A promise the test settles itself. */
function deferred() {
  let resolve: () => void = () => undefined;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

describe("a batch whose chat update failed after a partial save", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    // The first row saves, the second is refused.
    adapter.saveActivities.mockResolvedValueOnce({
      created: [],
      updated: [],
      deleted: [],
      createdMappings: [{ tempId: "record-activities-0", id: "act-0" }],
      errors: [{ id: "record-activities-1", action: "create", message: "refused" }],
    });
    adapter.updateToolResult.mockRejectedValueOnce(new Error("not stored"));
  });

  it("never retries the chat update beside a save of the remaining rows", async () => {
    render(<>{toolUi.render?.({ result, toolCallId: "call" })}</>);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Confirm 2 Activities" }));
    expect(await screen.findByText(NOT_UPDATED)).toBeInTheDocument();
    const remaining = screen.getByRole("button", { name: "Confirm 1 Activity" });
    expect(remaining).toBeEnabled();

    // While the retry is in flight, the remaining row can't be saved.
    const retry = deferred();
    adapter.updateToolResult.mockReturnValueOnce(retry.promise);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(remaining).toBeDisabled();
    retry.resolve();
    await waitFor(() => expect(screen.queryByText(NOT_UPDATED)).not.toBeInTheDocument());
    expect(remaining).toBeEnabled();

    expect(adapter.saveActivities).toHaveBeenCalledTimes(1);
    expect(adapter.updateToolResult).toHaveBeenCalledTimes(2);
    expect(adapter.updateToolResult.mock.calls[1][0]).toEqual(
      adapter.updateToolResult.mock.calls[0][0],
    );
  });

  it("can't retry the chat update while the remaining rows are being saved", async () => {
    render(<>{toolUi.render?.({ result, toolCallId: "call" })}</>);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Confirm 2 Activities" }));
    expect(await screen.findByText(NOT_UPDATED)).toBeInTheDocument();

    const save = deferred();
    adapter.saveActivities.mockReturnValueOnce(
      save.promise.then(() => ({
        created: [],
        updated: [],
        deleted: [],
        createdMappings: [{ tempId: "record-activities-1", id: "act-1" }],
        errors: [],
      })),
    );
    await user.click(screen.getByRole("button", { name: "Confirm 1 Activity" }));
    expect(screen.getByRole("button", { name: "Try again" })).toBeDisabled();
    save.resolve();
    await waitFor(() => expect(screen.queryByText(NOT_UPDATED)).not.toBeInTheDocument());
  });

  it("doesn't call a batch saved when every row was refused", async () => {
    adapter.saveActivities.mockReset();
    adapter.saveActivities.mockResolvedValueOnce({
      created: [],
      updated: [],
      deleted: [],
      createdMappings: [],
      errors: [{ action: "create", message: "refused" }],
    });
    render(<>{toolUi.render?.({ result, toolCallId: "call" })}</>);
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Confirm 2 Activities" }));
    await waitFor(() => expect(adapter.updateToolResult).toHaveBeenCalledTimes(1));
    expect(screen.queryByText(NOT_UPDATED)).not.toBeInTheDocument();
  });
});
