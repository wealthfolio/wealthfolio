import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { PrivacyProvider } from "@/context/privacy-context";
import type { Account } from "@/lib/types";
import { fireEvent, render, screen, waitFor, within } from "@/test/render";

import type { TransactionRowVM } from "../lib/transactions-helpers";
import type { CashActivity } from "../types/cash-activity";
import type { SubscriptionsOverview, SubscriptionView } from "../types/subscription";
import { TransactionCard } from "./transaction-card";
import { TransactionRowActions } from "./transaction-row-actions";

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  decide: vi.fn(),
  createPayee: vi.fn(),
  setActivityPayees: vi.fn(),
  update: vi.fn(),
}));
vi.mock("../adapters/subscriptions", () => ({
  getSubscriptions: mocks.get,
  decideSubscription: mocks.decide,
  updateSubscription: mocks.update,
  mergeSubscriptionDuplicates: vi.fn(),
}));
vi.mock("../adapters/payees", () => ({
  listPayees: () => Promise.resolve([]),
  getPayeeUsage: () => Promise.resolve([]),
  createPayee: mocks.createPayee,
  setActivityPayees: mocks.setActivityPayees,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "America/Toronto", baseCurrency: "USD" } }),
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn(), success: vi.fn() } }));
// The phone card's menu asks the platform for haptics.
vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  usePlatform: () => ({ isIOS: false, isMobile: false }),
}));
// What the phone card's category and event pickers read.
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
// The payee list measures itself.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

const netflix = { id: "p-netflix", name: "Netflix" };
const terms = {
  direction: "outflow" as const,
  currency: "USD",
  cadence: "monthly" as const,
  anchorDate: "2026-10-09",
  expectedAmount: 15.99,
};

function activity(more: Partial<CashActivity> = {}): CashActivity {
  return {
    id: "tx-1",
    accountId: "acct",
    activityType: "WITHDRAWAL",
    status: "POSTED",
    // The evening of the 9th in Toronto.
    activityDate: "2026-11-10T02:00:00Z",
    currency: "USD",
    cashFlowBucket: "spending",
    netAmount: -15.99,
    payee: netflix,
    assignments: [],
    splits: [],
    ...more,
  } as unknown as CashActivity;
}

const overview = (more: Partial<SubscriptionsOverview> = {}): SubscriptionsOverview => ({
  currency: "USD",
  subscriptions: [],
  dismissed: [],
  proposals: [],
  totals: [],
  ...more,
});

// A saved recurring payment that the transaction tx-1 paid.
const saved = {
  ...terms,
  id: "s-1",
  payeeId: "p-netflix",
  payee: netflix,
  status: "active",
  varies: false,
  nextDate: "2026-12-09",
  late: null,
  newAmount: null,
  lastPayment: null,
  duplicateIds: [],
  payments: [{ activityId: "tx-1", date: "2026-11-09", amount: 15.99 }],
  priceChanges: [],
  yearlyAmount: 191.88,
  categoryId: null,
  dueDates: [],
} satisfies SubscriptionView;

function renderMenu(row: CashActivity, data = overview()) {
  mocks.get.mockResolvedValue(data);
  const handler = vi.fn();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <PrivacyProvider>
        <MemoryRouter>
          <TransactionRowActions
            row={
              {
                activity: row,
                category: null,
                splitCount: 0,
                needsReview: false,
              } as TransactionRowVM
            }
            account={{ id: "acct", accountType: "CASH", currency: "USD" } as Account}
            onMarkReimbursement={handler}
            onEditSplits={handler}
            onEdit={handler}
            onDuplicate={handler}
            onDelete={handler}
          />
        </MemoryRouter>
      </PrivacyProvider>
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

async function openMenu(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: /actions/i }));
  await screen.findByRole("menuitem", { name: /edit/i });
}

beforeEach(() => {
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.decide.mockResolvedValue({});
  mocks.setActivityPayees.mockResolvedValue(undefined);
});

describe("Make recurring", () => {
  it.each([
    ["a transfer", activity({ cashFlowBucket: "neutral" })],
    ["a pending payment", activity({ status: "PENDING" } as Partial<CashActivity>)],
    ["a refund", activity({ netAmount: 15.99 })],
    [
      "income in an excluded category",
      activity({ cashFlowBucket: "income", netAmount: 100, visibleIncomeAmount: 0 }),
    ],
    ["spending in an excluded category", activity({ visibleSpendingAmount: 0 })],
  ])("is not offered for %s", async (_, row) => {
    const user = renderMenu(row);
    await openMenu(user);
    expect(screen.queryByRole("menuitem", { name: /recurring/i })).toBe(null);
  });

  it("saves the payee, amount and day, how often the user says", async () => {
    const user = renderMenu(activity());
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "Make recurring…" }));
    const sheet = within(await screen.findByRole("dialog"));
    expect(sheet.getByText("Netflix")).toBeInTheDocument();
    expect(sheet.getByLabelText("Expected amount (USD)")).toHaveValue("15.99");
    expect(sheet.getByRole("radio", { name: "Every month" })).toBeChecked();
    expect(
      sheet.getByText("Starting from Nov 9, 2026, the day of this transaction."),
    ).toBeVisible();

    await user.click(sheet.getByRole("radio", { name: "Every year" }));
    await user.click(sheet.getByRole("button", { name: "Track as recurring" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.decide).toHaveBeenCalledOnce();
    expect(mocks.decide.mock.lastCall?.[0]).toEqual({
      ...terms,
      payeeId: "p-netflix",
      cadence: "yearly",
      anchorDate: "2026-11-09",
      status: "active",
      activityIds: ["tx-1"],
      varies: false,
    });
    expect(mocks.setActivityPayees).not.toHaveBeenCalled();
  });

  it("saves a bill whose amount varies as one", async () => {
    const user = renderMenu(activity());
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "Make recurring…" }));
    const sheet = within(await screen.findByRole("dialog"));
    await user.click(sheet.getByRole("switch", { name: "Amount varies" }));
    await user.click(sheet.getByRole("button", { name: "Track as recurring" }));
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledOnce());
    expect(mocks.decide.mock.lastCall?.[0]).toMatchObject({ varies: true });
  });

  it("writes nothing for an amount the backend would refuse", async () => {
    const user = renderMenu(activity({ payee: null, suggestedPayeeName: "City Gym" }));
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "Make recurring…" }));
    const sheet = within(await screen.findByRole("dialog"));
    await user.click(sheet.getByRole("button", { name: "Payee" }));
    await user.click(await screen.findByRole("option", { name: 'Add "City Gym"' }));
    const save = sheet.getByRole("button", { name: "Track as recurring" });
    expect(save).toBeEnabled();
    const amount = sheet.getByLabelText("Expected amount (USD)");
    await user.clear(amount);
    await user.type(amount, "1000000000001");
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest("form")!);
    expect(mocks.createPayee).not.toHaveBeenCalled();
    expect(mocks.setActivityPayees).not.toHaveBeenCalled();
    expect(mocks.decide).not.toHaveBeenCalled();
  });

  it("gives a transaction without a payee the one chosen first", async () => {
    mocks.createPayee.mockResolvedValue({ id: "p-gym", name: "City Gym" });
    const user = renderMenu(activity({ payee: null, suggestedPayeeName: "City Gym" }));
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "Make recurring…" }));
    const sheet = within(await screen.findByRole("dialog"));
    const save = sheet.getByRole("button", { name: "Track as recurring" });
    expect(save).toBeDisabled();

    await user.click(sheet.getByRole("button", { name: "Payee" }));
    await user.click(await screen.findByRole("option", { name: 'Add "City Gym"' }));
    await user.click(save);
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledOnce());
    expect(mocks.createPayee).toHaveBeenCalledWith({ name: "City Gym" });
    expect(mocks.setActivityPayees).toHaveBeenCalledWith(["tx-1"], "p-gym");
    expect(mocks.decide.mock.lastCall?.[0]).toMatchObject({ payeeId: "p-gym" });
    expect(mocks.setActivityPayees.mock.invocationCallOrder[0]).toBeLessThan(
      mocks.decide.mock.invocationCallOrder[0],
    );
  });

  it("confirms the payments found that it is part of", async () => {
    const user = renderMenu(
      activity(),
      overview({
        proposals: [
          {
            ...terms,
            payee: netflix,
            nextDate: "2026-12-09",
            payments: [{ activityId: "tx-1", date: "2026-11-09", amount: 15.99 }],
          },
        ],
      }),
    );
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "Confirm as recurring" }));
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledOnce());
    expect(mocks.decide.mock.lastCall?.[0]).toEqual({
      ...terms,
      payeeId: "p-netflix",
      status: "active",
      activityIds: ["tx-1"],
    });
    expect(screen.queryByRole("dialog")).toBe(null);
  });

  it("opens the recurring payment it paid", async () => {
    const user = renderMenu(activity(), overview({ subscriptions: [saved] }));
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "View recurring" }));
    const sheet = within(await screen.findByRole("dialog"));
    expect(sheet.getByText("$191.88")).toBeInTheDocument();
  });

  it("keeps the sheet open, with the saved setting, when the amount is set to vary", async () => {
    mocks.update.mockResolvedValue({ ...saved, varies: true });
    const user = renderMenu(activity(), overview({ subscriptions: [saved] }));
    await openMenu(user);
    await user.click(await screen.findByRole("menuitem", { name: "View recurring" }));
    const sheet = within(await screen.findByRole("dialog"));
    mocks.get.mockResolvedValue(overview({ subscriptions: [{ ...saved, varies: true }] }));
    await user.click(sheet.getByRole("switch", { name: "Amount varies" }));
    await waitFor(() => expect(mocks.update).toHaveBeenCalledWith("s-1", { varies: true }));
    await waitFor(() => expect(sheet.getByRole("switch", { name: "Amount varies" })).toBeChecked());
  });
});

describe("Recurring actions on a phone's transaction card", () => {
  function renderCard(row: CashActivity, data = overview()) {
    mocks.get.mockResolvedValue(data);
    const handler = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <PrivacyProvider>
          <MemoryRouter>
            <TransactionCard
              row={
                {
                  activity: row,
                  category: null,
                  splitCount: 0,
                  needsReview: false,
                } as TransactionRowVM
              }
              account={{ id: "acct", accountType: "CASH", currency: "USD" } as Account}
              event={null}
              eventTypeColor={null}
              showAccount={false}
              selectionMode={false}
              isSelected={false}
              onToggleSelect={handler}
              onAssignCategory={handler}
              onClearCategory={handler}
              onMarkReimbursement={handler}
              onEditSplits={handler}
              onEdit={handler}
              onDuplicate={handler}
              onDelete={handler}
            />
          </MemoryRouter>
        </PrivacyProvider>
      </QueryClientProvider>,
    );
    return userEvent.setup();
  }
  const openCardMenu = (user: ReturnType<typeof userEvent.setup>) =>
    user.click(screen.getByRole("button", { name: "Row actions" }));

  it("reads the payments only once the menu opens, and makes a new one", async () => {
    const user = renderCard(activity());
    expect(mocks.get).not.toHaveBeenCalled();
    await openCardMenu(user);
    const make = await screen.findByRole("button", { name: "Make recurring…" });
    await waitFor(() => expect(make).toBeEnabled());
    await user.click(make);
    const sheet = within(await screen.findByRole("dialog"));
    await user.click(sheet.getByRole("button", { name: "Track as recurring" }));
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledOnce());
    expect(mocks.decide.mock.lastCall?.[0]).toMatchObject({
      payeeId: "p-netflix",
      activityIds: ["tx-1"],
    });
  });

  it("is not offered for a transfer", async () => {
    const user = renderCard(activity({ cashFlowBucket: "neutral" }));
    await openCardMenu(user);
    expect(await screen.findByRole("button", { name: "Duplicate" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /recurring/i })).toBe(null);
    expect(mocks.get).not.toHaveBeenCalled();
  });

  it("confirms the payments found that it is part of", async () => {
    const user = renderCard(
      activity(),
      overview({
        proposals: [
          {
            ...terms,
            payee: netflix,
            nextDate: "2026-12-09",
            payments: [{ activityId: "tx-1", date: "2026-11-09", amount: 15.99 }],
          },
        ],
      }),
    );
    await openCardMenu(user);
    await user.click(await screen.findByRole("button", { name: "Confirm as recurring" }));
    await waitFor(() => expect(mocks.decide).toHaveBeenCalledOnce());
    expect(mocks.decide.mock.lastCall?.[0]).toMatchObject({
      status: "active",
      activityIds: ["tx-1"],
    });
  });

  it("opens the recurring payment it paid", async () => {
    const user = renderCard(activity(), overview({ subscriptions: [saved] }));
    await openCardMenu(user);
    await user.click(await screen.findByRole("button", { name: "View recurring" }));
    const sheet = within(await screen.findByRole("dialog"));
    expect(sheet.getByText("$191.88")).toBeInTheDocument();
  });
});
