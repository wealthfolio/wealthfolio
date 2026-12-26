import { ActivitySplitReviewProvider } from "@/features/spending/components/activity-split-review-provider";
import { render, screen, waitFor } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

const adapter = vi.hoisted(() => ({
  createActivity: vi.fn(),
  deleteActivity: vi.fn(),
  updateToolResult: vi.fn(),
  logger: { error: vi.fn() },
}));
const runtime = vi.hoisted(() => ({ threadId: null as string | null }));
const toolUi = vi.hoisted(() => ({
  render: undefined as ((props: { result: unknown }) => ReactNode) | undefined,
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
vi.mock("@/hooks/use-settings", () => ({ useSettings: () => ({ data: { baseCurrency: "USD" } }) }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("../../hooks/use-runtime-context", () => ({
  useRuntimeContext: () => ({ currentThreadId: runtime.threadId }),
}));
import "./record-activity-tool-ui";

describe.each(["FEE", "TAX"])("editing an AI %s draft", (activityType) => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapter.createActivity.mockResolvedValue({ id: "created-charge" });
  });

  it.each(["untouched", "changed", "cleared"])(
    "submits the %s FX rate on creation",
    async (edit) => {
      const result = {
        draft: {
          activityType,
          activityDate: "2026-04-01",
          accountId: "usd-account",
          amount: 5,
          currency: "EUR",
          fxRate: 1.08,
          priceSource: "none",
          quoteMode: "MARKET",
          isCustomAsset: false,
        },
        validation: { isValid: true, missingFields: [], errors: [] },
        availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
        availableSubtypes: [],
      };
      render(
        <MemoryRouter>
          <QueryClientProvider client={new QueryClient()}>
            <ActivitySplitReviewProvider>{toolUi.render?.({ result })}</ActivitySplitReviewProvider>
          </QueryClientProvider>
        </MemoryRouter>,
      );
      const user = userEvent.setup();
      await user.click(screen.getByRole("button", { name: "Edit" }));
      await user.click(screen.getByTestId("advanced-options-button"));
      await user.type(screen.getByRole("textbox", { name: /notes/i }), "Edited note only");
      if (edit !== "untouched") {
        await user.clear(screen.getByTestId("fx-rate-input"));
        if (edit === "changed") await user.type(screen.getByTestId("fx-rate-input"), "1.35");
      }
      await user.click(screen.getByRole("button", { name: /update/i }));
      await waitFor(() => expect(adapter.createActivity).toHaveBeenCalledTimes(1));
      expect(adapter.createActivity.mock.calls[0][0]).toMatchObject({
        activityType,
        currency: "EUR",
        comment: "Edited note only",
        fxRate: edit === "untouched" ? "1.08" : edit === "changed" ? "1.35" : null,
      });
    },
  );
});

describe("an AI draft with a payee", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapter.createActivity.mockResolvedValue({ id: "created-withdrawal" });
  });

  it("shows the payee in review and edit, and saves it", async () => {
    const result = {
      draft: {
        activityType: "WITHDRAWAL",
        activityDate: "2026-04-01",
        accountId: "usd-account",
        amount: 12,
        currency: "USD",
        payee: "Corner Cafe",
        priceSource: "none",
        quoteMode: "MARKET",
        isCustomAsset: false,
      },
      validation: { isValid: true, missingFields: [], errors: [] },
      availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
      availableSubtypes: [],
    };
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ActivitySplitReviewProvider>{toolUi.render?.({ result })}</ActivitySplitReviewProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    expect(screen.getByText("Corner Cafe")).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Edit" }));
    expect(screen.getByText("Corner Cafe")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /update/i }));
    await waitFor(() => expect(adapter.createActivity).toHaveBeenCalledTimes(1));
    expect(adapter.createActivity.mock.calls[0][0]).toMatchObject({ payee: "Corner Cafe" });
  });
});

// #3161: the draft names the stored asset's own pricing mode, and saving it
// sends that mode.
describe.each(["BUY", "SELL"])("an AI %s draft of a stored asset", (activityType) => {
  beforeEach(() => {
    vi.clearAllMocks();
    adapter.createActivity.mockResolvedValue({ id: "created-trade" });
  });

  it.each(["MANUAL", "MARKET"])("saves with its %s pricing mode", async (pricingMode) => {
    const result = {
      draft: {
        activityType,
        activityDate: "2026-04-01",
        symbol: "ACMEX",
        assetId: "acme-id",
        assetName: "Acme Robotics Inc.",
        quoteCcy: "USD",
        instrumentType: "EQUITY",
        accountId: "usd-account",
        quantity: 3,
        unitPrice: 128,
        currency: "USD",
        priceSource: "user",
        pricingMode,
        isCustomAsset: false,
      },
      validation: { isValid: true, missingFields: [], errors: [] },
      availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
      resolvedAsset: {
        assetId: "acme-id",
        symbol: "ACMEX",
        name: "Acme Robotics Inc.",
        currency: "USD",
        instrumentType: "EQUITY",
      },
      availableSubtypes: [],
    };
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ActivitySplitReviewProvider>{toolUi.render?.({ result })}</ActivitySplitReviewProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    await userEvent.setup().click(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(adapter.createActivity).toHaveBeenCalledTimes(1));
    expect(adapter.createActivity.mock.calls[0][0]).toMatchObject({
      asset: { id: "acme-id", symbol: "ACMEX", quoteMode: pricingMode },
    });
  });
});

const depositResult = {
  draft: {
    activityType: "DEPOSIT",
    activityDate: "2026-04-01",
    accountId: "usd-account",
    amount: 100,
    currency: "USD",
    priceSource: "none",
    quoteMode: "MARKET",
    isCustomAsset: false,
  },
  validation: { isValid: true, missingFields: [], errors: [] },
  availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
  availableSubtypes: [],
};

describe("an activity saved while the chat can't be updated", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    runtime.threadId = "thread";
    adapter.createActivity.mockResolvedValue({ id: "created-deposit" });
    adapter.updateToolResult.mockRejectedValueOnce(new Error("not stored"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("says so and retries only the chat update", async () => {
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ActivitySplitReviewProvider>
            {toolUi.render?.({ result: depositResult, toolCallId: "call" } as { result: unknown })}
          </ActivitySplitReviewProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Confirm" }));
    expect(
      await screen.findByText("Saved, but this chat couldn't be updated."),
    ).toBeInTheDocument();

    adapter.updateToolResult.mockResolvedValue(undefined);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(
        screen.queryByText("Saved, but this chat couldn't be updated."),
      ).not.toBeInTheDocument(),
    );
    expect(adapter.createActivity).toHaveBeenCalledTimes(1);
    expect(adapter.updateToolResult).toHaveBeenCalledTimes(2);
    expect(adapter.updateToolResult.mock.calls[1][0]).toEqual(
      adapter.updateToolResult.mock.calls[0][0],
    );
    expect(adapter.updateToolResult.mock.calls[0][0]).toMatchObject({
      threadId: "thread",
      toolCallId: "call",
      resultPatch: { submitted: true, createdActivityId: "created-deposit" },
    });
  });

  it("can't be confirmed again while the chat is being updated", async () => {
    let finishUpdate: () => void = () => undefined;
    adapter.updateToolResult.mockReset();
    adapter.updateToolResult.mockReturnValueOnce(
      new Promise<void>((resolve) => {
        finishUpdate = resolve;
      }),
    );
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ActivitySplitReviewProvider>
            {toolUi.render?.({ result: depositResult, toolCallId: "call" } as { result: unknown })}
          </ActivitySplitReviewProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(adapter.updateToolResult).toHaveBeenCalledTimes(1));
    // The update is still pending; the card already shows the saved activity.
    expect(screen.getByText("Activity Recorded")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Confirm" })).not.toBeInTheDocument();
    finishUpdate();
    expect(adapter.createActivity).toHaveBeenCalledTimes(1);
  });
});

describe("editing an AI buy draft", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    runtime.threadId = null;
    adapter.createActivity.mockResolvedValue({
      id: "created-buy",
      accountId: "usd-account",
      amount: "100",
      currency: "USD",
    });
  });

  it("can add a cash deposit with the buy", async () => {
    const result = {
      draft: {
        activityType: "BUY",
        activityDate: "2026-04-01",
        accountId: "usd-account",
        symbol: "AAPL",
        quantity: 10,
        unitPrice: 10,
        amount: 100,
        currency: "USD",
        priceSource: "none",
        quoteMode: "MARKET",
        isCustomAsset: false,
      },
      validation: { isValid: true, missingFields: [], errors: [] },
      availableAccounts: [{ id: "usd-account", name: "USD account", currency: "USD" }],
      availableSubtypes: [],
    };
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ActivitySplitReviewProvider>{toolUi.render?.({ result })}</ActivitySplitReviewProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Edit" }));
    await user.click(screen.getByTestId("advanced-options-button"));
    await user.click(screen.getByRole("checkbox", { name: "Include cash deposit" }));
    await user.click(screen.getByRole("button", { name: /update/i }));
    await waitFor(() => expect(adapter.createActivity).toHaveBeenCalledTimes(2));
    expect(adapter.createActivity.mock.calls[1][0]).toMatchObject({
      activityType: "DEPOSIT",
      amount: "100",
      currency: "USD",
    });
  });
});
