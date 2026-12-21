import { fireEvent, render, screen, waitFor } from "@/test/render";
import type { ComponentProps } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ListPayeesContentImpl, RecurringPaymentsContentImpl } from "./payees-recurring-tool-uis";
import {
  PayeeChangeContentImpl,
  RecurringChangeContentImpl,
  TransactionPayeesContentImpl,
} from "./spending-review-tool-uis";

const mocks = vi.hoisted(() => ({
  updateResult: vi.fn(),
  updatePayee: vi.fn(),
  mergePayee: vi.fn(),
  removePayee: vi.fn(),
  setPayees: vi.fn(),
  decide: vi.fn(),
  updateSubscription: vi.fn(),
}));
const message = vi.hoisted(() => ({ status: "complete" }));
vi.mock("@/adapters", () => ({ updateToolResult: mocks.updateResult }));
// The card's message, as assistant-ui reports it.
vi.mock("@assistant-ui/react", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@assistant-ui/react")>()),
  useAuiState: <T,>(selector: (state: unknown) => T) =>
    selector({ optional: { message: { status: { type: message.status } } } }),
}));
vi.mock("@/features/spending/hooks/use-payees", () => ({
  usePayeeMutations: () => ({
    update: { mutateAsync: mocks.updatePayee, isPending: false },
    merge: { mutateAsync: mocks.mergePayee, isPending: false },
    remove: { mutateAsync: mocks.removePayee, isPending: false },
  }),
  useSetActivityPayees: () => ({ mutateAsync: mocks.setPayees, isPending: false }),
  usePayeeIndex: () => undefined,
}));
vi.mock("@/features/spending/hooks/use-subscriptions", () => ({
  useSubscriptionMutations: () => ({
    decide: { mutateAsync: mocks.decide, isPending: false },
    update: { mutateAsync: mocks.updateSubscription, isPending: false },
  }),
}));
vi.mock("../../hooks/use-runtime-context", () => ({
  useRuntimeContext: () => ({ currentThreadId: "thread" }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

const base = {
  toolCallId: "call",
  args: {},
  argsText: "{}",
  status: { type: "complete" },
};

/** A completed tool call with this result, for any of the cards. */
function props<P>(toolName: string, result: unknown): P {
  return { ...base, toolName, result } as unknown as P;
}

const merge = {
  change: {
    action: "merge",
    payeeId: "p-amzn",
    expectedName: "AMZN Mktp",
    name: null,
    targetPayeeId: "p-amazon",
    expectedTargetName: "Amazon",
  },
  effect: "Every transaction…",
  counts: { transactionCount: 23, ruleCount: 0, mergedCount: 0 },
  targetCounts: { transactionCount: 61, ruleCount: 1, mergedCount: 1 },
};

beforeEach(() => {
  vi.clearAllMocks();
  message.status = "complete";
  for (const fn of Object.values(mocks)) fn.mockResolvedValue(undefined);
});

describe("payee change card", () => {
  it("merges the reviewed payees, records it, and reopens as done", async () => {
    const first = render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", merge)}
      />,
    );
    expect(screen.getByText("AMZN Mktp")).toBeInTheDocument();
    expect(screen.getByText("23 transactions")).toBeInTheDocument();
    expect(screen.getByText("61 transactions")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Merge payee" }));
    await waitFor(() => expect(mocks.updateResult).toHaveBeenCalled());
    expect(mocks.mergePayee).toHaveBeenCalledWith({ id: "p-amzn", targetId: "p-amazon" });
    const patch = mocks.updateResult.mock.calls[0][0].resultPatch;
    expect(mocks.updateResult.mock.calls[0][0]).toMatchObject({
      threadId: "thread",
      toolCallId: "call",
    });
    expect(patch).toMatchObject({ draftStatus: "applied" });
    first.unmount();

    render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", {
          data: { ...merge, ...patch },
          meta: patch,
        })}
      />,
    );
    expect(screen.getByRole("button", { name: "Merged" })).toBeDisabled();
    expect(mocks.mergePayee).toHaveBeenCalledTimes(1);
  });

  it("renames and deletes with the draft's own values", async () => {
    const rename = render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", {
          change: { action: "rename", payeeId: "p-1", expectedName: "AMZN", name: "Amazon" },
        })}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Rename payee" }));
    await waitFor(() =>
      expect(mocks.updatePayee).toHaveBeenCalledWith({ id: "p-1", patch: { name: "Amazon" } }),
    );
    rename.unmount();

    render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", {
          change: { action: "delete", payeeId: "p-2", expectedName: "Costco" },
          counts: { transactionCount: 38, ruleCount: 2, recurringCount: 0, mergedCount: 1 },
        })}
      />,
    );
    // What the delete reaches; none is listed where it reaches nothing.
    expect(screen.getByText("38 transactions stay, without a payee")).toBeInTheDocument();
    expect(screen.getByText("2 rules no longer use it")).toBeInTheDocument();
    expect(screen.getByText("1 payee merged into it is deleted too")).toBeInTheDocument();
    expect(screen.queryByText(/recurring payment/)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Delete payee" }));
    await waitFor(() => expect(mocks.removePayee).toHaveBeenCalledWith("p-2"));
  });

  it("offers a retry and records nothing when the save fails", async () => {
    mocks.mergePayee.mockRejectedValueOnce(new Error("gone"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", merge)}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Merge payee" }));
    expect(await screen.findByRole("button", { name: "Try again" })).toBeEnabled();
    expect(screen.getByText("The change wasn't saved. Try again.")).toBeInTheDocument();
    expect(mocks.updateResult).not.toHaveBeenCalled();
  });

  it("retries only the chat update when the save worked but the chat wasn't updated", async () => {
    mocks.updateResult.mockRejectedValueOnce(new Error("not stored"));
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", merge)}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Merge payee" }));
    expect(
      await screen.findByText("Saved, but this chat couldn't be updated."),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merged" })).toBeDisabled();

    // A retry that fails again keeps the notice and its button.
    mocks.updateResult.mockRejectedValueOnce(new Error("still not stored"));
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByText("Saved, but this chat couldn't be updated.")).toBeInTheDocument();
    await waitFor(() => expect(mocks.updateResult).toHaveBeenCalledTimes(2));
    expect(await screen.findByRole("button", { name: "Try again" })).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(
        screen.queryByText("Saved, but this chat couldn't be updated."),
      ).not.toBeInTheDocument(),
    );
    expect(mocks.mergePayee).toHaveBeenCalledTimes(1);
    expect(mocks.updateResult).toHaveBeenCalledTimes(3);
    expect(mocks.updateResult.mock.calls[2][0]).toEqual(mocks.updateResult.mock.calls[0][0]);
  });

  it("can't be saved while its message is still streaming", () => {
    message.status = "running";
    render(
      <PayeeChangeContentImpl
        {...props<ComponentProps<typeof PayeeChangeContentImpl>>("prepare_payee_change", merge)}
      />,
    );
    const button = screen.getByRole("button", { name: "Merge payee" });
    expect(button).toBeDisabled();
    fireEvent.click(button);
    expect(mocks.mergePayee).not.toHaveBeenCalled();
  });
});

describe("transaction payees card", () => {
  const rows = Array.from({ length: 7 }, (_, i) => ({
    activityId: `a-${i}`,
    date: "2026-11-28T00:00:00Z",
    // The stored amount is unsigned; the card shows the signed one.
    amount: 8.4,
    netAmount: i === 0 ? 8.4 : -8.4,
    currency: "USD",
    // The bank's text first, the note when there is none.
    description: i === 6 ? null : `CRNR BKRY ${i}`,
    notes: i === 6 ? "Coffee with Sam" : null,
    payeeId: null,
    payeeName: null,
  }));
  const draft = (payeeId: string | null, newPayeeName: string | null) => ({
    change: {
      payeeId,
      newPayeeName,
      expected: rows.map((row) => ({ activityId: row.activityId, payeeId: null })),
    },
    payeeName: newPayeeName,
    createsPayee: newPayeeName !== null,
    transactions: rows,
  });

  it("creates the new payee on the reviewed transactions", async () => {
    render(
      <TransactionPayeesContentImpl
        {...props<ComponentProps<typeof TransactionPayeesContentImpl>>(
          "prepare_transaction_payees",
          draft(null, "Corner Bakery"),
        )}
      />,
    );
    expect(screen.getByText("Set payee on 7 transactions")).toBeInTheDocument();
    // Every row the button changes is listed.
    expect(screen.getByText("CRNR BKRY 5")).toBeInTheDocument();
    expect(screen.getByText("Coffee with Sam")).toBeInTheDocument();
    expect(screen.getByText("$8.40")).toBeInTheDocument();
    expect(screen.getAllByText("-$8.40")).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: "Set payee" }));
    await waitFor(() => expect(mocks.updateResult).toHaveBeenCalled());
    expect(mocks.setPayees).toHaveBeenCalledWith({
      activityIds: rows.map((row) => row.activityId),
      payee: { name: "Corner Bakery" },
    });
  });

  it("clears the payee when the draft sets none", async () => {
    render(
      <TransactionPayeesContentImpl
        {...props<ComponentProps<typeof TransactionPayeesContentImpl>>(
          "prepare_transaction_payees",
          draft(null, null),
        )}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Clear payee" }));
    await waitFor(() =>
      expect(mocks.setPayees).toHaveBeenCalledWith(expect.objectContaining({ payee: null })),
    );
  });
});

describe("recurring change card", () => {
  it("dismisses the reviewed proposal exactly as drafted", async () => {
    const decision = {
      payeeId: "p-apple",
      direction: "outflow",
      currency: "CAD",
      cadence: "yearly",
      anchorDate: "2026-02-11",
      expectedAmount: 129,
      status: "dismissed",
      activityIds: [],
      varies: false,
    };
    render(
      <RecurringChangeContentImpl
        {...props<ComponentProps<typeof RecurringChangeContentImpl>>(
          "prepare_recurring_payment_change",
          {
            change: { decide: decision },
            summary: "Apple yearly 129 CAD: dismiss",
            payee: { id: "p-apple", name: "Apple" },
            nextDate: "2027-02-11",
            paymentCount: 2,
          },
        )}
      />,
    );
    expect(screen.getByText("Apple")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledWith(decision));
  });

  it("pauses a saved one and sends only what the draft sets", async () => {
    render(
      <RecurringChangeContentImpl
        {...props<ComponentProps<typeof RecurringChangeContentImpl>>(
          "prepare_recurring_payment_change",
          {
            change: {
              update: {
                subscriptionId: "s-1",
                patch: {
                  status: "paused",
                  expectedAmount: null,
                  cadence: null,
                  anchorDate: null,
                  varies: null,
                },
                currentStatus: "active",
                currentAmount: 15.49,
              },
            },
            summary: "Netflix: status paused",
            payee: { id: "p-netflix", name: "Netflix" },
            currency: "USD",
          },
        )}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    await waitFor(() =>
      expect(mocks.updateSubscription).toHaveBeenCalledWith({
        id: "s-1",
        patch: { status: "paused" },
      }),
    );
  });
});

it("saves a status and a price change together and shows both", async () => {
  render(
    <RecurringChangeContentImpl
      {...props<ComponentProps<typeof RecurringChangeContentImpl>>(
        "prepare_recurring_payment_change",
        {
          change: {
            update: {
              subscriptionId: "s-1",
              patch: { status: "paused", expectedAmount: 2700 },
              currentStatus: "active",
              currentAmount: 2600,
            },
          },
          summary: "",
          payee: { id: "p-employer", name: "Employer" },
          direction: "inflow",
          cadence: "biweekly",
          currency: "USD",
          nextDate: "2026-12-19",
        },
      )}
    />,
  );
  // The schedule, the status change and the new price, income with a plus.
  expect(screen.getByText(/Every 2 weeks/)).toBeInTheDocument();
  expect(screen.getByText("Paused")).toBeInTheDocument();
  expect(screen.getByText("Active")).toBeInTheDocument();
  expect(screen.getByText(/\+\$2,700\.00/)).toBeInTheDocument();
  // A paused payment is not expected again, so no note says it will be.
  expect(screen.queryByText(/Future payments/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Pause" }));
  await waitFor(() =>
    expect(mocks.updateSubscription).toHaveBeenCalledWith({
      id: "s-1",
      patch: { status: "paused", expectedAmount: 2700 },
    }),
  );
});

it("shows a new price against the current one", () => {
  render(
    <RecurringChangeContentImpl
      {...props<ComponentProps<typeof RecurringChangeContentImpl>>(
        "prepare_recurring_payment_change",
        {
          change: {
            update: {
              subscriptionId: "s-1",
              patch: { status: null, expectedAmount: 17.99 },
              currentStatus: "active",
              currentAmount: 15.49,
            },
          },
          summary: "",
          payee: { id: "p-netflix", name: "Netflix" },
          currency: "USD",
        },
      )}
    />,
  );
  expect(screen.getByText(/15\.49/)).toHaveClass("line-through");
  expect(screen.getByText("+16%")).toBeInTheDocument();
});

describe("payee and recurring read cards", () => {
  const context = { availability: "available" };

  it("lists payees with their usage", () => {
    render(
      <ListPayeesContentImpl
        {...props<ComponentProps<typeof ListPayeesContentImpl>>("list_payees", {
          context,
          currency: "USD",
          payees: [
            {
              id: "p-costco",
              name: "Costco",
              transactionCount: 38,
              spent: 4210.55,
              income: 0,
              lastDate: "2026-12-06T00:00:00Z",
              importedNames: [],
              missingRates: true,
            },
            {
              id: "p-employer",
              name: "Employer",
              transactionCount: 24,
              spent: 0,
              income: 62400,
              lastDate: "2026-12-05T00:00:00Z",
              importedNames: [],
              missingRates: false,
            },
          ],
          totalCount: 42,
          offset: 0,
          limit: 2,
          hasMore: true,
        })}
      />,
    );
    expect(screen.getByText("Costco")).toBeInTheDocument();
    expect(screen.getByText("42 payees")).toBeInTheDocument();
    expect(screen.getByText("Showing 2 of 42")).toBeInTheDocument();
    // A payer shows what came in; a total missing a rate is marked.
    expect(screen.getByText("+$62,400.00")).toBeInTheDocument();
    expect(screen.getByText("$4,210.55*")).toBeInTheDocument();
    expect(screen.getByText("* Leaves out amounts with no exchange rate.")).toBeInTheDocument();
  });

  it("says when Spending is off instead of listing", () => {
    render(
      <ListPayeesContentImpl
        {...props<ComponentProps<typeof ListPayeesContentImpl>>("list_payees", {
          context: { availability: "disabled" },
          currency: "USD",
          payees: [],
          totalCount: 0,
          offset: 0,
          limit: 25,
          hasMore: false,
        })}
      />,
    );
    expect(screen.queryByText("Payees")).not.toBeInTheDocument();
  });

  it("shows saved recurring payments apart from proposals", () => {
    render(
      <RecurringPaymentsContentImpl
        {...props<ComponentProps<typeof RecurringPaymentsContentImpl>>("get_recurring_payments", {
          context,
          currency: "USD",
          totals: [
            { direction: "outflow", count: 1, monthly: 15.49, yearly: 185.88, byCurrency: [] },
            // No rate for the euros: each currency's total instead.
            {
              direction: "inflow",
              count: 2,
              monthly: null,
              yearly: null,
              byCurrency: [
                { currency: "USD", monthly: 100, count: 1 },
                { currency: "EUR", monthly: 50, count: 1 },
              ],
            },
          ],
          subscriptions: [
            {
              id: "s-1",
              payee: { id: "p-netflix", name: "Netflix" },
              direction: "outflow",
              status: "paused",
              currency: "USD",
              cadence: "monthly",
              expectedAmount: 15.49,
              newAmount: 17.99,
              nextDate: null,
            },
          ],
          proposals: [
            {
              payee: { id: "p-apple", name: "Apple" },
              direction: "outflow",
              currency: "USD",
              cadence: "yearly",
              anchorDate: "2026-02-11",
              expectedAmount: 129,
              nextDate: "2027-02-11",
              paymentCount: 2,
            },
          ],
        })}
      />,
    );
    expect(screen.getByText("Netflix")).toBeInTheDocument();
    // The new price its payments moved to, as in the totals.
    expect(screen.getByText("$17.99")).toBeInTheDocument();
    expect(screen.getByText(/\$100\.00 \+ €50\.00/)).toBeInTheDocument();
    // So the subtitle doesn't call those amounts the base currency.
    expect(
      screen.getByText("Active ones per month, by currency where a rate is missing"),
    ).toBeInTheDocument();
    expect(screen.queryByText("Active ones per month, in the base currency")).toBeNull();
    expect(screen.getByText("Paused")).toBeInTheDocument();
    expect(screen.getByText("Found, not confirmed yet")).toBeInTheDocument();
    expect(screen.getByText("Apple")).toBeInTheDocument();
  });
});
