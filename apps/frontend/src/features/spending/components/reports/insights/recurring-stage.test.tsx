import { act, render, screen, waitFor, within } from "@/test/render";
import { PrivacyProvider } from "@/context/privacy-context";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type {
  SubscriptionProposal,
  SubscriptionsOverview,
  SubscriptionTotals,
  SubscriptionView,
} from "../../../types/subscription";
import { RecurringStage } from "./recurring-stage";

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  decide: vi.fn(),
  update: vi.fn(),
  merge: vi.fn(),
  suggestions: vi.fn(),
  toastError: vi.fn(),
  toastSuccess: vi.fn(),
  timezone: undefined as string | undefined,
}));
vi.mock("../../../adapters/payees", () => ({
  getPayeeSuggestions: mocks.suggestions,
  acceptPayeeSuggestions: vi.fn(),
  undoPayeeSuggestions: vi.fn(),
  getPayeeUsage: () =>
    Promise.resolve([
      {
        payeeId: "p-netflix",
        transactionCount: 22,
        spent: 0,
        income: 0,
        lastDate: "2026-11-05T12:00:00Z",
        importedNames: [],
        missingRates: false,
      },
    ]),
}));
vi.mock("../../../adapters/subscriptions", () => ({
  getSubscriptions: mocks.get,
  decideSubscription: mocks.decide,
  updateSubscription: mocks.update,
  mergeSubscriptionDuplicates: mocks.merge,
}));
vi.mock("sonner", () => ({
  toast: { error: mocks.toastError, success: mocks.toastSuccess },
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: mocks.timezone } }),
}));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: () => ({
    data: {
      categories: [
        {
          id: "cat_entertainment",
          taxonomyId: "spending_categories",
          parentId: null,
          name: "Entertainment",
          icon: null,
          color: "#ff0000",
        },
        {
          id: "cat_streaming",
          taxonomyId: "spending_categories",
          parentId: "cat_entertainment",
          name: "Streaming",
          icon: null,
          color: null,
        },
      ],
    },
  }),
}));

const terms = {
  direction: "outflow",
  currency: "USD",
  cadence: "monthly",
  anchorDate: "2026-01-05",
  expectedAmount: 10,
} as const;
const view = (
  id: string,
  name: string,
  more: Partial<SubscriptionView> = {},
): SubscriptionView => ({
  ...terms,
  id,
  payeeId: `p-${id}`,
  payee: { id: `p-${id}`, name },
  status: "active",
  varies: false,
  nextDate: "2026-12-05",
  late: null,
  newAmount: null,
  lastPayment: { activityId: "a", date: "2026-11-05", amount: 10.5 },
  duplicateIds: [],
  payments: [],
  priceChanges: [],
  yearlyAmount: 120,
  categoryId: null,
  dueDates: [],
  ...more,
});
const found = (
  id: string,
  name: string,
  more: Partial<SubscriptionProposal> = {},
): SubscriptionProposal => ({
  ...terms,
  payee: { id: `p-${id}`, name },
  nextDate: "2026-12-07",
  payments: [
    { activityId: `${id}-1`, date: "2026-09-07", amount: 10 },
    { activityId: `${id}-2`, date: "2026-10-07", amount: 10 },
    { activityId: `${id}-3`, date: "2026-11-07", amount: 10 },
  ],
  ...more,
});
const total = (more: Partial<SubscriptionTotals>): SubscriptionTotals => ({
  direction: "outflow",
  count: 1,
  monthly: 10,
  yearly: 120,
  byCurrency: [{ currency: "USD", monthly: 10, count: 1 }],
  withoutRate: 0,
  thisMonth: null,
  ...more,
});
const overview = (more: Partial<SubscriptionsOverview> = {}): SubscriptionsOverview => ({
  currency: "USD",
  subscriptions: [],
  dismissed: [],
  proposals: [],
  totals: [],
  ...more,
});

function renderCard(...overviews: SubscriptionsOverview[]) {
  for (const value of overviews.slice(0, -1)) mocks.get.mockResolvedValueOnce(value);
  if (overviews.length > 0) mocks.get.mockResolvedValue(overviews[overviews.length - 1]);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const { container, unmount } = render(
    <QueryClientProvider client={client}>
      <PrivacyProvider>
        <MemoryRouter>
          <RecurringStage />
        </MemoryRouter>
      </PrivacyProvider>
    </QueryClientProvider>,
  );
  const refresh = () => act(() => client.refetchQueries());
  return { container, unmount, refresh, user: userEvent.setup() };
}

/** Opens the review of the payments found. */
async function openFound(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Review" }));
  return within(await screen.findByRole("dialog"));
}

/** The payments found, listed in place while none is confirmed. */
const foundInPlace = async () =>
  within(await screen.findByRole("region", { name: /^Found \d+ recurring payments?$/ }));

/** The figure under a label. */
const figure = (label: string) => screen.getByText(label).nextElementSibling;

/** Opens the sheet of the subscription with this name, from where it is first. */
async function openSheet(user: ReturnType<typeof userEvent.setup>, name: string) {
  const [first] = await screen.findAllByRole("button", { name: new RegExp(name) });
  await user.click(first);
  return within(await screen.findByRole("dialog"));
}

/** The day the tests run on. */
const TODAY = "2026-12-01";

beforeEach(() => {
  // Only the date: what is upcoming counts from today.
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 11, 1, 12));
  // Not every mock: the setup's own are still needed.
  for (const mock of [mocks.get, mocks.decide, mocks.update, mocks.merge, mocks.suggestions]) {
    mock.mockReset();
  }
  mocks.toastError.mockReset();
  mocks.toastSuccess.mockReset();
  mocks.timezone = undefined;
  mocks.suggestions.mockResolvedValue([]);
  localStorage.clear();
});

afterEach(() => {
  vi.useRealTimers();
});

/** The rows of a group, in order, without the avatars. */
const group = (name: string) =>
  within(screen.getByRole("region", { name }))
    .getAllByRole("button")
    .map((row) =>
      [...row.children]
        .slice(1)
        .map((part) => part.textContent)
        .join(""),
    );

describe("what it shows", () => {
  it("is empty without subscriptions, and can be tried again after a failure", async () => {
    mocks.get.mockRejectedValueOnce(new Error("offline"));
    const { container, user } = renderCard(overview());
    // Queued before the overview, so the first read fails.
    expect(await screen.findByText("Recurring payments could not load.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("No recurring payments yet")).toBeInTheDocument();
    expect(container).not.toHaveTextContent("$");
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  // Recurring payments are found by payee, so that is the way out of it.
  it("offers the payees found while it is empty, and no longer once it is not", async () => {
    mocks.suggestions.mockResolvedValue([
      {
        key: "cafe",
        name: "Cafe",
        transactionCount: 3,
        total: 12,
        missingRates: false,
        texts: ["CAFE 1"],
      },
    ]);
    const { refresh } = renderCard(
      overview(),
      overview({ subscriptions: [view("netflix", "Netflix")] }),
    );
    const callout = within(await screen.findByRole("status"));
    expect(callout.getByText("Names found for 3 transactions without a payee.")).toBeVisible();
    expect(callout.getByRole("button", { name: "Review" })).toBeEnabled();

    await refresh();
    await waitFor(() => expect(screen.queryByRole("status")).not.toBeInTheDocument());
  });

  it("sums them up, names what was found, and lists what is expected and what is not", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix"),
          view("job", "Employer", { direction: "inflow", expectedAmount: 3000 }),
          view("gym", "Gym", { status: "paused", nextDate: null }),
          view("news", "News", { status: "cancelled", nextDate: null, cadence: "yearly" }),
        ],
        proposals: [found("cloud", "Cloud", { cadence: "biweekly" })],
        totals: [total({}), total({ direction: "inflow", monthly: 3000, yearly: 36000 })],
      }),
    );
    expect(await screen.findByText("$120.00 per year · 1 active")).toBeInTheDocument();
    expect(figure("Per month")).toHaveTextContent("$10.00/ mo");
    expect(screen.getByText("+$3,000.00 income a month")).toBeInTheDocument();

    // Income keeps its sign, and inactive ones wait at the end.
    expect(group("Coming up")).toEqual([
      "EmployerEvery month · Dec 5 · In 4 days+$3,000.00",
      "NetflixEvery month · Dec 5 · In 4 days$10.00",
    ]);
    await user.click(screen.getByText("2 paused or cancelled"));
    expect(screen.getByText("Every month · Paused")).toBeVisible();

    // What was found is named, and reviewed apart.
    expect(screen.queryByText("Cloud")).not.toBeInTheDocument();
    expect(screen.getByText("Spotted 1 more in your transactions: Cloud")).toBeInTheDocument();
    const proposals = await openFound(user);
    expect(proposals.getByText("Every 2 weeks · Next on Dec 7")).toBeInTheDocument();
    expect(proposals.getByText("3 payments, last on Nov 7")).toBeInTheDocument();
  });

  it("counts as due this month only what has a day in it", async () => {
    renderCard(
      overview({
        subscriptions: [
          // Due in October, still late, and next in January.
          view("quarter", "Quarter", {
            cadence: "quarterly",
            nextDate: "2026-10-30",
            late: { expectedDate: "2026-10-30", imported: true },
            dueDates: ["2027-01-30"],
          }),
          view("done", "Done", {
            nextDate: "2027-01-01",
            payments: [{ activityId: "p", date: "2026-12-01", amount: 10 }],
            dueDates: ["2026-12-01", "2027-01-01"],
          }),
        ],
        totals: [total({ thisMonth: { paid: 10, left: 0 } })],
      }),
    );
    // Still listed as coming up, and not in the month's count.
    expect(await screen.findByText("Quarter")).toBeInTheDocument();
    expect(screen.getByText("1 of 1 paid")).toBeInTheDocument();
  });

  it("counts payments, so one due again this month counts what it already paid", async () => {
    renderCard(
      overview({
        subscriptions: [
          view("mortgage", "Mortgage", {
            cadence: "biweekly",
            nextDate: "2026-12-15",
            payments: [{ activityId: "m", date: "2026-12-01", amount: 10 }],
            dueDates: ["2026-12-01", "2026-12-15", "2026-12-29"],
          }),
        ],
        totals: [total({ thisMonth: { paid: 10, left: 20 } })],
      }),
    );
    // Still coming up, as it is due again, while its payment is counted.
    expect(await screen.findByText("Coming up")).toBeInTheDocument();
    expect(screen.getByText("1 of 3 paid")).toBeInTheDocument();
    expect(screen.getByText("$10.00 paid so far")).toBeInTheDocument();
  });

  it("groups them by this month, and orders them by date or size", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("small", "Small", {
            nextDate: "2026-12-20",
            yearlyAmount: 120,
            dueDates: ["2026-12-20"],
          }),
          view("large", "Large", {
            nextDate: "2026-12-03",
            yearlyAmount: 600,
            dueDates: ["2026-12-03"],
          }),
          view("done", "Done", {
            nextDate: "2027-01-01",
            payments: [{ activityId: "p", date: "2026-12-01", amount: 10 }],
          }),
          view("yearly", "Yearly", { nextDate: "2027-03-01", cadence: "yearly" }),
          // Due last month, and still in its grace days.
          view("past", "Past", { nextDate: "2026-11-28", dueDates: ["2026-12-28"] }),
          // Received, which is not one of the payments made.
          view("salary", "Salary", {
            direction: "inflow",
            nextDate: "2027-01-01",
            payments: [{ activityId: "s", date: "2026-12-01", amount: 10 }],
          }),
        ],
        totals: [total({ thisMonth: { paid: 10, left: 60 } })],
      }),
    );
    await screen.findByText("Coming up");
    expect(group("Coming up").map((row) => row?.split("Every")[0])).toEqual([
      "Past",
      "Large",
      "Small",
    ]);
    expect(group("Coming up")[0]).toBe("PastEvery month · Nov 28$10.00");
    expect(group("Paid this month")).toEqual([
      "DoneEvery month · Paid Dec 1$10.00",
      "SalaryEvery month · Received Dec 1+$10.00",
    ]);
    expect(group("Later").map((row) => row?.split("Every")[0])).toEqual(["Yearly"]);
    expect(screen.getByText("1 of 4 paid")).toBeInTheDocument();
    expect(screen.getByText("$60.00 left to pay")).toBeInTheDocument();
    expect(screen.getByText("$10.00 paid so far")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Biggest" }));
    expect(group("Coming up").map((row) => row?.split("Every")[0])).toEqual([
      "Large",
      "Past",
      "Small",
    ]);
    await user.click(screen.getByRole("button", { name: "Soonest" }));
  });

  it.each([
    // 20:00 UTC on November 30 is already December 1 in Kiritimati.
    ["Pacific/Kiritimati", "December 2026", "Dec 1 · Today"],
    ["Pacific/Pago_Pago", "November 2026", "Dec 1 · Tomorrow"],
  ])("counts today in the app's timezone, %s", async (timezone, month, due) => {
    vi.setSystemTime(new Date("2026-11-30T20:00:00Z"));
    mocks.timezone = timezone;
    renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", { nextDate: "2026-12-01", dueDates: ["2026-12-01"] }),
        ],
      }),
    );
    expect(await screen.findByText(month)).toBeInTheDocument();
    expect(screen.getByText(`Every month · ${due}`)).toBeInTheDocument();
  });

  it("marks the days they are paid and due, a month at a time", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", { dueDates: ["2026-12-05", "2027-01-05"] }),
          view("done", "Done", {
            nextDate: "2027-01-01",
            dueDates: ["2027-01-01"],
            payments: [{ activityId: "p", date: "2026-12-01", amount: 10 }],
          }),
          // Due on the 5th and posted a day later: paid, and due no more.
          view("posted", "Posted", {
            nextDate: "2027-01-05",
            dueDates: ["2026-12-05", "2027-01-05"],
            payments: [{ activityId: "q", date: "2026-12-06", amount: 10 }],
          }),
          // Not paid on the 2nd: still due that day, at its new price.
          view("missed", "Missed", {
            nextDate: "2027-01-02",
            late: { expectedDate: "2026-12-02", imported: true },
            newAmount: 12,
            dueDates: ["2026-12-02", "2027-01-02"],
          }),
        ],
      }),
    );
    const day = (key: string) => document.querySelector(`[data-day="${key}"]`);
    expect(await screen.findByText("December 2026")).toBeInTheDocument();
    expect(day("2026-12-05")).toHaveClass("border-foreground/40");
    expect(day("2026-12-01")).toHaveClass("bg-success-subtle");
    expect(day("2026-12-06")).toHaveAttribute("aria-label", "December 6, 2026: Posted");
    expect(day("2026-12-06")).toHaveClass("bg-success-subtle");
    // A day without payments is not a button.
    expect(day("2026-12-03")?.tagName).toBe("SPAN");
    await user.click(screen.getByRole("button", { name: "December 2, 2026: Missed" }));
    expect(
      within(await screen.findByRole("dialog"))
        .getByText("Missed")
        .closest("li"),
    ).toHaveTextContent("MissedDue$12.00");
    // Only spending is shown, so the legend says paid and due.
    expect(screen.getByText("Paid").parentElement).toHaveTextContent("PaidDue");
    await user.keyboard("{Escape}");

    // A day lists what falls on it.
    await user.click(screen.getByRole("button", { name: "December 5, 2026: Netflix" }));
    const popover = within(await screen.findByRole("dialog"));
    expect(popover.getByText("Netflix").closest("li")).toHaveTextContent("NetflixDue$10.00");
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Next month" }));
    expect(screen.getByText("January 2027")).toBeInTheDocument();
    expect(day("2027-01-05")).toHaveClass("border-foreground/40");
    expect(day("2027-01-01")).toHaveAttribute("aria-label", "January 1, 2027: Done");
  });

  it("opens a recurring payment from its line in a day's list", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", { dueDates: ["2026-12-05"] }),
          view("gym", "Gym", { dueDates: ["2026-12-05"], yearlyAmount: 480 }),
        ],
      }),
    );
    await user.click(await screen.findByRole("button", { name: "December 5, 2026: Netflix, Gym" }));
    const popover = within(await screen.findByRole("dialog"));
    await user.click(popover.getByRole("button", { name: /Gym/ }));
    // The day's list gives way to the sheet of the one chosen.
    const sheet = within(await screen.findByRole("dialog", { name: "Gym" }));
    expect(sheet.getByText("Yearly cost").nextElementSibling).toHaveTextContent("$480.00");
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
  });

  it("marks today also on a day with payments", async () => {
    renderCard(
      overview({
        subscriptions: [
          view("due", "Due", { nextDate: TODAY, dueDates: [TODAY] }),
          view("other", "Other", { dueDates: ["2026-12-20"] }),
        ],
      }),
    );
    const day = (key: string) => document.querySelector(`[data-day="${key}"]`);
    expect(await screen.findByText("December 2026")).toBeInTheDocument();
    expect(day(TODAY)?.tagName).toBe("BUTTON");
    expect(day(TODAY)).toHaveAttribute("aria-current", "date");
    expect(day(TODAY)).toHaveClass("after:bg-current", "border-foreground/40");
    expect(day("2026-12-20")).not.toHaveAttribute("aria-current");
    expect(day("2026-12-20")).not.toHaveClass("after:bg-current");
  });

  it("says income is received and expected, not paid and due", async () => {
    const salary = view("job", "Employer", {
      direction: "inflow",
      nextDate: "2027-01-01",
      dueDates: ["2027-01-01"],
      payments: [{ activityId: "s", date: "2026-12-01", amount: 3000 }],
    });
    const pension = view("pension", "Pension", {
      direction: "inflow",
      nextDate: "2026-12-28",
      dueDates: ["2026-12-28"],
    });
    const { user, unmount } = renderCard(overview({ subscriptions: [salary, pension] }));
    // Its row, where it was received this month.
    const [row] = await screen.findAllByRole("button", { name: /Employer/ });
    expect(row).toHaveTextContent("Received Dec 1");
    expect(row).not.toHaveTextContent("Paid");
    // The calendar's legend and a day's list.
    const legend = screen.getByText("Received").parentElement;
    expect(legend).toHaveTextContent("ReceivedExpected");
    await user.click(screen.getByRole("button", { name: "December 1, 2026: Employer" }));
    let popover = within(await screen.findByRole("dialog"));
    expect(popover.getByRole("button", { name: /Employer/ })).toHaveTextContent(
      "EmployerReceived$3,000.00",
    );
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "December 28, 2026: Pension" }));
    popover = within(await screen.findByRole("dialog"));
    expect(popover.getByRole("button", { name: /Pension/ })).toHaveTextContent(
      "PensionExpected$10.00",
    );
    unmount();

    // With spending beside it, the legend names both.
    renderCard(overview({ subscriptions: [salary, view("netflix", "Netflix")] }));
    expect(await screen.findByText("Paid or received")).toBeInTheDocument();
    expect(screen.getByText("Due or expected")).toBeInTheDocument();
  });

  it("goes back a year, with what was paid, also by one stopped since", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("gym", "Gym", {
            status: "cancelled",
            nextDate: null,
            dueDates: [],
            payments: [
              { activityId: "a", date: "2025-12-03", amount: 40 },
              { activityId: "b", date: "2026-11-03", amount: 45 },
            ],
          }),
        ],
      }),
    );
    expect(await screen.findByText("December 2026")).toBeInTheDocument();
    const previous = screen.getByRole("button", { name: "Previous month" });
    await user.click(previous);
    await user.click(screen.getByRole("button", { name: "November 3, 2026: Gym" }));
    expect(within(await screen.findByRole("dialog")).getByText("Paid")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    for (let month = 1; month < 12; month++) await user.click(previous);
    expect(screen.getByText("December 2025")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "December 3, 2025: Gym" })).toBeInTheDocument();
    expect(previous).toBeDisabled();
  });

  it("says where the money goes, by top category a month", async () => {
    renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", { categoryId: "cat_streaming", yearlyAmount: 120 }),
          view("gym", "Gym", { categoryId: null, yearlyAmount: 240 }),
          view("job", "Employer", { direction: "inflow", categoryId: "cat_streaming" }),
        ],
      }),
    );
    const where = within(
      (await screen.findByRole("heading", { name: "Where it goes" })).parentElement!,
    );
    expect(where.getAllByRole("listitem").map((row) => row.textContent)).toEqual([
      "Uncategorized$20.00 / mo",
      "Entertainment$10.00 / mo",
    ]);
  });

  it("leaves out where the money goes when nothing is paid out", async () => {
    renderCard(overview({ subscriptions: [view("job", "Employer", { direction: "inflow" })] }));
    await screen.findByText("Employer");
    expect(screen.queryByRole("heading", { name: "Where it goes" })).not.toBeInTheDocument();
    // The calendar's card is the only one beside the list.
    expect(screen.getByText("December 2026").closest("[data-slot=card]")?.nextElementSibling).toBe(
      null,
    );
  });

  it("gives each currency's total when one has no exchange rate", async () => {
    renderCard(
      overview({
        subscriptions: [view("netflix", "Netflix")],
        totals: [
          total({
            count: 3,
            monthly: null,
            yearly: null,
            withoutRate: 1,
            byCurrency: [
              { currency: "EUR", monthly: 20, count: 2 },
              { currency: "USD", monthly: 10, count: 1 },
            ],
          }),
        ],
      }),
    );
    expect((await screen.findByText("Per month")).parentElement).toHaveTextContent(
      "Per month€20.00$10.00No single total: 1 of 3 has no exchange rate. · 3 active",
    );
  });

  it("never says a missing payment was not made", async () => {
    const late = (imported: boolean) => ({ expectedDate: "2026-11-05", imported });
    renderCard(
      overview({
        subscriptions: [
          view("a", "Imported", { late: late(true) }),
          view("b", "Waiting", { late: late(false) }),
        ],
      }),
    );
    await screen.findByText("Coming up");
    expect(group("Coming up")).toEqual([
      "ImportedEvery month · Dec 5 · In 4 daysNov 5 payment not found$10.00",
      "WaitingEvery month · Dec 5 · In 4 daysNov 5 not imported yet$10.00",
    ]);
    expect(document.body).not.toHaveTextContent(/missed|unpaid|overdue/i);
  });

  // As in the app's other forms, the field to edit an amount shows it.
  it("hides the amounts it shows in privacy mode", async () => {
    localStorage.setItem("privacy-settings", "true");
    const { user } = renderCard(
      overview({
        subscriptions: [view("netflix", "Netflix", { newAmount: 13 })],
        dismissed: [view("gym", "Gym", { status: "dismissed" })],
        proposals: [found("cloud", "Cloud")],
        totals: [total({})],
      }),
    );
    expect(await screen.findByText("Per month")).toBeInTheDocument();
    expect(figure("Per month")).toHaveTextContent("••••");
    expect(document.body).not.toHaveTextContent("$");
    const sheet = await openSheet(user, "Netflix");
    expect(sheet.getByRole("button", { name: "Use ••••" })).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent("$");
  });

  it("shows the first rows of a long list, and the rest on request", async () => {
    const names = Array.from({ length: 12 }, (_, index) => `Plan ${index + 1}`);
    const { user } = renderCard(overview({ proposals: names.map((name) => found(name, name)) }));
    const proposals = await foundInPlace();
    proposals.getByText("Plan 10");
    expect(proposals.queryByText("Plan 11")).not.toBeInTheDocument();
    await user.click(proposals.getByRole("button", { name: "Show more" }));
    expect(proposals.getByText("Plan 12")).toBeInTheDocument();
  });

  // Nothing else on the tab means anything until one is confirmed.
  it("lists what was found in place while none is confirmed, until the last is decided", async () => {
    mocks.decide.mockResolvedValue({});
    const { user } = renderCard(
      overview({ proposals: [found("cloud", "Cloud"), found("gym", "Gym")] }),
      overview({
        subscriptions: [view("cloud", "Cloud")],
        proposals: [found("gym", "Gym")],
        totals: [total({})],
      }),
    );
    const proposals = await foundInPlace();
    expect(
      proposals.getByText("Confirm the ones you pay on a schedule, or dismiss them."),
    ).toBeVisible();
    expect(proposals.getByRole("link", { name: "Open transactions →" })).toHaveAttribute(
      "href",
      "/activities?tab=spending",
    );
    expect(screen.queryByRole("button", { name: "Review" })).not.toBeInTheDocument();
    // There is nothing else to show yet.
    expect(proposals.queryByRole("button", { name: "Done for now" })).not.toBeInTheDocument();
    // Beside them, what is confirmed adds up.
    const confirmed = () => within(screen.getByRole("region", { name: "Your recurring payments" }));
    expect(confirmed().getByText("The payments you confirm add up here.")).toBeVisible();
    // One line a row; a found payment's next date can be past, so it is not said.
    expect(proposals.getAllByText("Every month · 3 payments, last on Nov 7")).toHaveLength(2);
    expect(proposals.queryByText(/Next on/)).not.toBeInTheDocument();

    // Confirming the first keeps the rest where they are, and adds it up beside them.
    await user.click(proposals.getByRole("button", { name: "Confirm Cloud" }));
    await waitFor(() => expect(confirmed().getByText("Cloud")).toBeInTheDocument());
    expect(figure("Per month")).toHaveTextContent("$10.00/ mo");
    expect(confirmed().getByText("1 active")).toBeInTheDocument();
    const rest = await foundInPlace();
    expect(rest.getByRole("button", { name: "Confirm Gym" })).toBeEnabled();
    expect(rest.queryByText("Cloud")).not.toBeInTheDocument();
    // The calendar waits until the review is done.
    expect(screen.queryByRole("button", { name: /next month/i })).not.toBeInTheDocument();

    // The rest can wait: the overview comes back, with them named in it.
    await user.click(rest.getByRole("button", { name: "Done for now" }));
    expect(await screen.findByText("Spotted 1 more in your transactions: Gym")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: /^Found/ })).not.toBeInTheDocument();
  });

  it("names the year of a found payment's last one when it is not this year", async () => {
    const payments = [
      { activityId: "domain-1", date: "2024-12-20", amount: 10 },
      { activityId: "domain-2", date: "2025-12-20", amount: 10 },
    ];
    renderCard(
      overview({
        proposals: [
          found("domain", "Domain", { cadence: "yearly", payments }),
          found("gym", "Gym"),
        ],
      }),
    );
    const proposals = await foundInPlace();
    expect(
      proposals.getByText("Every year · 2 payments, last on Dec 20, 2025"),
    ).toBeInTheDocument();
    expect(proposals.getByText("Every month · 3 payments, last on Nov 7")).toBeInTheDocument();
  });

  // Who has saved some, also only paused ones, keeps the overview.
  it("names what was found apart once one is saved, also a paused one", async () => {
    renderCard(
      overview({
        subscriptions: [view("gym", "Gym", { status: "paused", nextDate: null })],
        proposals: [found("cloud", "Cloud")],
      }),
    );
    expect(
      await screen.findByText("Spotted 1 more in your transactions: Cloud"),
    ).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: /^Found/ })).not.toBeInTheDocument();
  });

  it("adds up income confirmed while reviewing apart from spending", async () => {
    mocks.decide.mockResolvedValue({});
    const job = found("job", "Employer", { direction: "inflow", expectedAmount: 3000 });
    const { user } = renderCard(
      overview({ proposals: [job, found("gym", "Gym")] }),
      overview({
        subscriptions: [view("job", "Employer", { direction: "inflow", expectedAmount: 3000 })],
        proposals: [found("gym", "Gym")],
        totals: [total({ direction: "inflow", monthly: 3000, yearly: 36000 })],
      }),
    );
    await user.click((await foundInPlace()).getByRole("button", { name: "Confirm Employer" }));
    const confirmed = within(screen.getByRole("region", { name: "Your recurring payments" }));
    expect(await confirmed.findByText("+$3,000.00 income a month")).toBeInTheDocument();
    expect(confirmed.queryByText("Per month")).not.toBeInTheDocument();
  });

  it("lays out a name by its own direction", async () => {
    renderCard(overview({ subscriptions: [view("a", "مخبز الزاوية")] }));
    for (const name of await screen.findAllByText("مخبز الزاوية")) {
      expect(name).toHaveAttribute("dir", "auto");
    }
  });
});

describe("decisions", () => {
  it.each([
    ["Confirm Cloud", "active"],
    ["Dismiss Cloud", "dismissed"],
  ])("saves %s once, and reads the list again", async (name, status) => {
    let finish: () => void = () => undefined;
    mocks.decide.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
    const { user } = renderCard(overview({ proposals: [found("cloud", "Cloud")] }), overview());
    const button = (await foundInPlace()).getByRole("button", { name });
    await user.click(button);
    expect(button).toBeDisabled();
    await user.click(button);
    expect(screen.getByRole("button", { name: /Dismiss/ })).toBeDisabled();
    finish();
    await waitFor(() => expect(screen.queryByText("Cloud")).not.toBeInTheDocument());
    expect(mocks.decide).toHaveBeenCalledOnce();
    // What is confirmed keeps the payments it was found from.
    const activityIds = status === "active" ? ["cloud-1", "cloud-2", "cloud-3"] : [];
    expect(mocks.decide.mock.calls[0][0]).toEqual({
      ...terms,
      payeeId: "p-cloud",
      status,
      activityIds,
    });
  });

  it("lists what was dismissed, also alone, to confirm it after all", async () => {
    mocks.update.mockRejectedValueOnce(new Error("offline")).mockResolvedValue({});
    const dismissed = (id: string, name: string) =>
      view(id, name, { status: "dismissed", nextDate: null });
    const both = overview({ dismissed: [dismissed("gym", "Gym"), dismissed("news", "News")] });
    const { user } = renderCard(
      both,
      both,
      overview({ subscriptions: [view("gym", "Gym")], dismissed: [dismissed("news", "News")] }),
    );
    const summary = await screen.findByText("2 dismissed");
    expect(screen.getByText("Gym")).not.toBeVisible();
    await user.click(summary);
    const rows = screen.getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent("Every month");
    expect(rows[0]).toHaveTextContent("Last payment: $10.50 on Nov 5, 2026");
    expect(screen.queryByRole("button", { name: /Dismiss/ })).not.toBeInTheDocument();

    // It stays in the list when the save fails.
    const confirm = screen.getByRole("button", { name: "Confirm Gym" });
    await user.click(confirm);
    await waitFor(() => expect(mocks.toastError).toHaveBeenCalledOnce());
    await waitFor(() => expect(confirm).toBeEnabled());
    await user.click(confirm);
    expect(await screen.findByText("1 dismissed")).toBeInTheDocument();
    expect(mocks.update).toHaveBeenCalledTimes(2);
    expect(mocks.update).toHaveBeenLastCalledWith("gym", { status: "active" });
    expect(group("Coming up")[0]).toMatch(/^Gym/);
    expect(screen.queryByRole("button", { name: "Confirm Gym" })).not.toBeInTheDocument();
  });

  it("keeps a proposal when saving fails", async () => {
    mocks.decide.mockRejectedValue(new Error("offline"));
    const { user } = renderCard(overview({ proposals: [found("cloud", "Cloud")] }));
    const confirm = (await foundInPlace()).getByRole("button", { name: "Confirm Cloud" });
    await user.click(confirm);
    await waitFor(() => expect(mocks.toastError).toHaveBeenCalledOnce());
    await waitFor(() => expect(mocks.get).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("button", { name: "Confirm Cloud" })).toBeEnabled();
  });

  it.each([
    ["active", "Mark as paused", { status: "paused" }],
    ["active", "Mark as cancelled", { status: "cancelled" }],
    ["paused", "Mark as active", { status: "active" }],
    ["paused", "Mark as cancelled", { status: "cancelled" }],
    ["cancelled", "Mark as active", { status: "active" }],
    ["active", "Not a recurring payment", { status: "dismissed" }],
    ["cancelled", "Not a recurring payment", { status: "dismissed" }],
  ] as const)("for one that is %s, offers: %s", async (status, action, patch) => {
    mocks.update.mockResolvedValue({});
    const { user } = renderCard(overview({ subscriptions: [view("gym", "Gym", { status })] }));
    if (status !== "active") await user.click(await screen.findByText("1 paused or cancelled"));
    const sheet = await openSheet(user, "Gym");
    expect(
      sheet.queryByRole("button", {
        name: status === "active" ? "Mark as active" : "Mark as paused",
      }),
    ).toBe(null);
    await user.click(sheet.getByRole("button", { name: action }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.update).toHaveBeenCalledExactlyOnceWith("gym", patch);
  });

  it("saves another cadence with the day shown, so the dates follow from it", async () => {
    mocks.update.mockResolvedValue({});
    const { user } = renderCard(overview({ subscriptions: [view("gym", "Gym")] }));
    const sheet = await openSheet(user, "Gym");
    await user.click(sheet.getByRole("button", { name: "Edit schedule" }));
    const save = sheet.getByRole("button", { name: "Save" });
    expect(sheet.getByRole("radio", { name: "Every month" })).toBeChecked();
    // The next day it is due is the one shown.
    expect(sheet.getByRole("group", { name: "Due on" })).toHaveTextContent(/12.*5.*2026/);
    expect(save).toBeDisabled();

    await user.click(sheet.getByRole("radio", { name: "Every 3 months" }));
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.update).toHaveBeenCalledExactlyOnceWith("gym", {
      cadence: "quarterly",
      anchorDate: "2026-12-05",
    });
  });

  it("saves a valid, changed amount, or the one the last payments agree on", async () => {
    mocks.update.mockRejectedValueOnce(new Error("offline")).mockResolvedValue({});
    const { user } = renderCard(
      overview({ subscriptions: [view("netflix", "Netflix", { newAmount: 13 })] }),
    );
    let sheet = await openSheet(user, "Netflix");
    expect(sheet.getByText("The last payments were about $13.00.")).toBeInTheDocument();
    await user.click(sheet.getByRole("button", { name: "Edit expected amount" }));
    const save = sheet.getByRole("button", { name: "Save" });
    const amount = sheet.getByLabelText("Expected amount (USD)");
    expect(save).toBeDisabled();
    await user.clear(amount);
    expect(save).toBeDisabled();
    await user.type(amount, "0");
    expect(save).toBeDisabled();
    await user.clear(amount);
    await user.type(amount, "12.5");
    await user.click(save);
    // It stays open when the save fails.
    await waitFor(() => expect(mocks.toastError).toHaveBeenCalledOnce());
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.update).toHaveBeenLastCalledWith("netflix", { expectedAmount: 12.5 });

    sheet = await openSheet(user, "Netflix");
    await user.click(sheet.getByRole("button", { name: "Use $13.00" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.update).toHaveBeenLastCalledWith("netflix", { expectedAmount: 13 });
  });

  it("shows a year of payments, the yearly cost and the price changes", async () => {
    const monthsAgo = (count: number) => {
      const now = new Date();
      const month = new Date(now.getFullYear(), now.getMonth() - count, 5);
      return `${month.getFullYear()}-${String(month.getMonth() + 1).padStart(2, "0")}-05`;
    };
    const payments = [
      { activityId: "old", date: monthsAgo(14), amount: 9 },
      { activityId: "p1", date: monthsAgo(2), amount: 10 },
      // Another amount, which the server reads as the same price.
      { activityId: "p2", date: monthsAgo(1), amount: 10.2 },
      { activityId: "p3", date: monthsAgo(0), amount: 13 },
    ];
    const priceChanges = [
      { date: monthsAgo(2), from: 9, to: 10 },
      { date: monthsAgo(0), from: 10.2, to: 13 },
    ];
    const late = { expectedDate: monthsAgo(4), imported: true };
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", { payments, priceChanges, yearlyAmount: 120, late }),
        ],
      }),
    );
    const sheet = await openSheet(user, "Netflix");
    // The yearly cost leads, then what was paid, what comes next and what
    // was not found.
    expect(sheet.getByText("Yearly cost").nextElementSibling).toHaveTextContent("$120.00");
    expect(sheet.getByText("Paid, last 12 months").parentElement).toHaveTextContent(
      "$33.203 payments",
    );
    expect(sheet.getByText("Next payment").parentElement).toHaveTextContent("$10.00Dec 5, 2026");
    expect(sheet.getByText(/was not found\.$/)).toBeInTheDocument();
    // With the payee's transaction count once it is known.
    expect(await sheet.findByRole("link", { name: /22 transactions/ })).toHaveAttribute(
      "href",
      "/activities?tab=spending&payees=p-netflix",
    );
    const strip = sheet.getByRole("img", { name: "Paid in 3 of the last 12 months" });
    const cell = (month: string) => strip.querySelector(`[data-month="${month.slice(0, 7)}"]`);
    expect(cell(monthsAgo(0))).toHaveClass("bg-success/65");
    expect(cell(monthsAgo(4))).toHaveClass("border-warning");
    expect(cell(monthsAgo(3))).toHaveClass("bg-muted");
    // The amounts differ, so the heights follow them.
    expect(cell(monthsAgo(1))).not.toHaveStyle({ height: "100%" });
    const changes = sheet.getAllByText(/^Changed from/).map((line) => line.textContent);
    // Only what the server calls a price change, not every other amount.
    expect(changes).toHaveLength(2);
    expect(changes[1]).toMatch(/^Changed from \$10\.20 to \$13\.00 on /);
  });

  it("counts a yearly payment in the last 12 months until it is a year old", async () => {
    const payments = [
      { activityId: "a-year-ago", date: "2025-12-01", amount: 79 },
      { activityId: "days-later", date: "2025-12-06", amount: 89 },
    ];
    const { user } = renderCard(
      overview({ subscriptions: [view("vpn", "VPN", { cadence: "yearly", payments })] }),
    );
    const sheet = await openSheet(user, "VPN");
    expect(sheet.getByText("Paid, last 12 months").parentElement).toHaveTextContent(
      "$89.001 payment",
    );
    // The strip keeps its calendar months, which start in January.
    const strip = sheet.getByRole("img", { name: "Paid in 0 of the last 12 months" });
    expect(strip.querySelector("[data-month]")).toHaveAttribute("data-month", "2026-01");
  });

  it("shows the new price everywhere while it is offered", async () => {
    const { user } = renderCard(
      overview({
        subscriptions: [
          view("netflix", "Netflix", {
            newAmount: 13,
            yearlyAmount: 156,
            dueDates: ["2026-12-05"],
          }),
        ],
      }),
    );
    const row = (await screen.findAllByRole("button", { name: /Netflix/ }))[0];
    expect(row).toHaveTextContent("$13.00");
    expect(row).not.toHaveTextContent("$10.00");
    const sheet = await openSheet(user, "Netflix");
    expect(sheet.getByText("Yearly cost").parentElement).toHaveTextContent(
      "$156.00$13.00 · Every month",
    );
    expect(sheet.getByText("Next payment").parentElement).toHaveTextContent("$13.00");
    // The saved amount is still the one to edit.
    expect(sheet.getByText("Expected amount (USD)").parentElement).toHaveTextContent("$10.00");
  });

  it("saves that the amount varies", async () => {
    mocks.update.mockResolvedValue({});
    const { user } = renderCard(overview({ subscriptions: [view("power", "Power Co")] }));
    const sheet = await openSheet(user, "Power Co");
    const varies = sheet.getByRole("switch", { name: "Amount varies" });
    expect(varies).not.toBeChecked();
    expect(varies).toHaveAccessibleDescription(/Any amount on a due date counts/);
    await user.click(varies);
    await waitFor(() => expect(mocks.update).toHaveBeenLastCalledWith("power", { varies: true }));
    // The sheet stays, and the switch is its own undo: no toast offers one.
    expect(sheet.getByRole("switch", { name: "Amount varies" })).toBeInTheDocument();
    expect(mocks.toastSuccess).not.toHaveBeenCalled();
  });

  it("says what was saved, and puts the old values back on Undo", async () => {
    mocks.update.mockResolvedValue({});
    const saved = view("netflix", "Netflix", { status: "active", nextDate: "2026-12-05" });
    const { user } = renderCard(overview({ subscriptions: [saved] }));
    /** The last message, and what its Undo does. */
    const said = () => {
      const [message, options] = mocks.toastSuccess.mock.lastCall ?? [];
      return { message, label: options?.action?.label, undo: options?.action?.onClick };
    };
    const closed = () =>
      waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    for (const [button, message, status] of [
      ["Mark as paused", "Netflix marked as paused", "paused"],
      ["Mark as cancelled", "Netflix marked as cancelled", "cancelled"],
      ["Not a recurring payment", "Netflix is no longer a recurring payment", "dismissed"],
    ]) {
      const sheet = await openSheet(user, "Netflix");
      await user.click(sheet.getByRole("button", { name: button }));
      await closed();
      expect(mocks.update).toHaveBeenLastCalledWith("netflix", { status });
      expect(said()).toMatchObject({ message, label: "Undo" });
      await act(async () => said().undo());
      expect(mocks.update).toHaveBeenLastCalledWith("netflix", { status: "active" });
      expect(mocks.toastSuccess).toHaveBeenLastCalledWith("Change undone.");
    }

    // A saved amount goes back to the one it had.
    let sheet = await openSheet(user, "Netflix");
    await user.click(sheet.getByRole("button", { name: "Edit expected amount" }));
    await user.clear(sheet.getByLabelText("Expected amount (USD)"));
    await user.type(sheet.getByLabelText("Expected amount (USD)"), "12.5");
    await user.click(sheet.getByRole("button", { name: "Save" }));
    await closed();
    expect(said()).toMatchObject({ message: "Netflix saved", label: "Undo" });
    await act(async () => said().undo());
    expect(mocks.update).toHaveBeenLastCalledWith("netflix", { expectedAmount: 10 });

    // A schedule goes back to its cadence and the day it was saved with.
    sheet = await openSheet(user, "Netflix");
    await user.click(sheet.getByRole("button", { name: "Edit schedule" }));
    await user.click(sheet.getByRole("radio", { name: "Every year" }));
    await user.click(sheet.getByRole("button", { name: "Save" }));
    await closed();
    expect(mocks.update).toHaveBeenLastCalledWith("netflix", {
      cadence: "yearly",
      anchorDate: "2026-12-05",
    });
    const { undo } = said();
    await act(async () => undo());
    expect(mocks.update).toHaveBeenLastCalledWith("netflix", {
      cadence: "monthly",
      anchorDate: "2026-01-05",
    });

    // An Undo that fails says so.
    mocks.update.mockRejectedValueOnce(new Error("offline"));
    await act(async () => undo());
    expect(mocks.toastError).toHaveBeenCalledOnce();
  });

  it("explains what marking it paused or cancelled does", async () => {
    const { user } = renderCard(overview({ subscriptions: [view("netflix", "Netflix")] }));
    const sheet = await openSheet(user, "Netflix");
    const cancel = sheet.getByRole("button", { name: "Mark as cancelled" });
    expect(cancel.closest("section")).toHaveTextContent(
      "This only changes what Wealthfolio expects. It doesn't pause or cancel anything with the payee.",
    );
  });

  it("lists the payments matched to it, the newest first", async () => {
    const payments = Array.from({ length: 8 }, (_, index) => ({
      activityId: `p${index}`,
      date: `2026-${String(index + 1).padStart(2, "0")}-05`,
      amount: 10 + index,
    }));
    const { user } = renderCard(
      overview({ subscriptions: [view("netflix", "Netflix", { payments })] }),
    );
    const sheet = await openSheet(user, "Netflix");
    const list = within(sheet.getByRole("region", { name: "Matched payments" }));
    const rows = () => list.getAllByRole("listitem").map((row) => row.textContent);
    expect(rows()).toHaveLength(6);
    expect(rows()[0]).toBe("Aug 5, 2026$17.00");
    await user.click(list.getByRole("button", { name: "Show more" }));
    expect(rows()).toHaveLength(8);
    expect(rows()[7]).toBe("Jan 5, 2026$10.00");
  });

  it("moves focus into the form that Edit opens", async () => {
    const { user } = renderCard(overview({ subscriptions: [view("netflix", "Netflix")] }));
    const sheet = await openSheet(user, "Netflix");
    await user.click(sheet.getByRole("button", { name: "Edit expected amount" }));
    expect(sheet.getByLabelText("Expected amount (USD)")).toHaveFocus();
    await user.click(sheet.getByRole("button", { name: "Cancel" }));
    await user.click(sheet.getByRole("button", { name: "Edit schedule" }));
    expect(sheet.getByRole("radio", { name: "Every month" })).toHaveFocus();
  });

  it("follows an amount changed elsewhere until it is edited", async () => {
    const at = (expectedAmount: number) =>
      overview({ subscriptions: [view("netflix", "Netflix", { expectedAmount })] });
    const { refresh, user } = renderCard(at(10), at(12), at(14));
    const sheet = await openSheet(user, "Netflix");
    await user.click(sheet.getByRole("button", { name: "Edit expected amount" }));
    const amount = sheet.getByLabelText("Expected amount (USD)");
    expect(amount).toHaveValue("10");
    await refresh();
    await waitFor(() => expect(amount).toHaveValue("12"));
    expect(sheet.getByRole("button", { name: "Save" })).toBeDisabled();

    await user.clear(amount);
    await user.type(amount, "13");
    await refresh();
    expect(amount).toHaveValue("13");
    expect(sheet.getByRole("button", { name: "Save" })).toBeEnabled();
  });

  it("merges duplicates on request only", async () => {
    mocks.merge.mockResolvedValue("netflix");
    const { user } = renderCard(
      overview({ subscriptions: [view("netflix", "Netflix", { duplicateIds: ["b"] })] }),
      overview({ subscriptions: [view("netflix", "Netflix")] }),
    );
    await screen.findByText("Coming up");
    expect(group("Coming up")[0]).toContain("Saved more than once");
    const sheet = await openSheet(user, "Netflix");
    expect(mocks.merge).not.toHaveBeenCalled();
    await user.click(sheet.getByRole("button", { name: "Merge" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.merge.mock.calls[0][0]).toBe("netflix");
    await waitFor(() => expect(group("Coming up")[0]).not.toContain("more than"));
  });
});
