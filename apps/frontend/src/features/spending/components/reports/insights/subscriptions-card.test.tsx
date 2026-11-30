import { act, render, screen, waitFor, within } from "@/test/render";
import { PrivacyProvider } from "@/context/privacy-context";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type {
  SubscriptionProposal,
  SubscriptionsOverview,
  SubscriptionTotals,
  SubscriptionView,
} from "../../../types/subscription";
import { SubscriptionsCard } from "./subscriptions-card";

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  decide: vi.fn(),
  update: vi.fn(),
  merge: vi.fn(),
  toastError: vi.fn(),
}));
vi.mock("../../../adapters/subscriptions", () => ({
  getSubscriptions: mocks.get,
  decideSubscription: mocks.decide,
  updateSubscription: mocks.update,
  mergeSubscriptionDuplicates: mocks.merge,
}));
vi.mock("sonner", () => ({ toast: { error: mocks.toastError, success: vi.fn() } }));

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
  nextDate: "2026-12-05",
  late: null,
  newAmount: null,
  lastPayment: { activityId: "a", date: "2026-11-05", amount: 10.5 },
  duplicateIds: [],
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
  const { container } = render(
    <QueryClientProvider client={client}>
      <PrivacyProvider>
        <MemoryRouter>
          <SubscriptionsCard />
        </MemoryRouter>
      </PrivacyProvider>
    </QueryClientProvider>,
  );
  const refresh = () => act(() => client.refetchQueries());
  return { container, refresh, user: userEvent.setup() };
}

/** Opens the sheet of the subscription with this name. */
async function openSheet(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.click(await screen.findByRole("button", { name: new RegExp(name) }));
  return within(await screen.findByRole("dialog"));
}

beforeEach(() => {
  // Not every mock: the setup's own are still needed.
  for (const mock of Object.values(mocks)) mock.mockReset();
  localStorage.clear();
});

describe("what it shows", () => {
  it("is empty without subscriptions, and can be tried again after a failure", async () => {
    mocks.get.mockRejectedValueOnce(new Error("offline"));
    const { container, user } = renderCard(overview());
    // Queued before the overview, so the first read fails.
    expect(await screen.findByText("Subscriptions could not load.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });

  it("shows totals, then what was found, what is expected and what is not", async () => {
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
    expect(await screen.findByText("$10.00 per month")).toBeInTheDocument();
    expect(screen.getByText("$120.00 per year")).toBeInTheDocument();
    expect(screen.getByText("$3,000.00 per month")).toBeInTheDocument();

    expect(screen.getByRole("button", { name: /Netflix/ })).toHaveTextContent(
      "Every month · Next on Dec 5, 2026",
    );
    expect(screen.getByRole("button", { name: /Employer/ })).toHaveTextContent("+$3,000.00");
    const proposals = within(screen.getByRole("region", { name: "Found in your transactions" }));
    expect(proposals.getByText("Every 2 weeks · Next on Dec 7, 2026")).toBeInTheDocument();
    expect(proposals.getByText("3 payments, last on Nov 7, 2026")).toBeInTheDocument();

    await user.click(screen.getByText("2 paused or cancelled"));
    expect(screen.getByText("Every month · Paused")).toBeVisible();
    expect(screen.getByText("Every year · Cancelled")).toBeVisible();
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
    expect(await screen.findByText("€20.00 per month")).toBeInTheDocument();
    expect(screen.getByText("$10.00 per month")).toBeInTheDocument();
    expect(screen.queryByText(/per year/)).not.toBeInTheDocument();
    expect(screen.getByText("No single total: 1 of 3 has no exchange rate.")).toBeInTheDocument();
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
    expect(await screen.findByRole("button", { name: /Imported/ })).toHaveTextContent(
      "The payment expected on Nov 5, 2026 was not found.",
    );
    expect(screen.getByRole("button", { name: /Waiting/ })).toHaveTextContent(
      "Nothing is imported yet since Nov 5, 2026, when the payment was expected.",
    );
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
    expect(await screen.findByText("•••• per month")).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent("$");
    const sheet = await openSheet(user, "Netflix");
    expect(sheet.getByRole("button", { name: "Use ••••" })).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent("$");
  });

  it("shows the first rows of a long list, and the rest on request", async () => {
    const names = Array.from({ length: 7 }, (_, index) => `Plan ${index + 1}`);
    const { user } = renderCard(overview({ proposals: names.map((name) => found(name, name)) }));
    await screen.findByText("Plan 5");
    expect(screen.queryByText("Plan 6")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect(screen.getByText("Plan 7")).toBeInTheDocument();
  });

  it("lays out a name by its own direction", async () => {
    renderCard(overview({ subscriptions: [view("a", "مخبز الزاوية")] }));
    expect(await screen.findByText("مخبز الزاوية")).toHaveAttribute("dir", "auto");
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
    const button = await screen.findByRole("button", { name });
    await user.click(button);
    expect(button).toBeDisabled();
    await user.click(button);
    expect(screen.getByRole("button", { name: /Dismiss/ })).toBeDisabled();
    finish();
    await waitFor(() => expect(screen.queryByText("Cloud")).not.toBeInTheDocument());
    expect(mocks.decide).toHaveBeenCalledOnce();
    expect(mocks.decide.mock.calls[0][0]).toEqual({ ...terms, payeeId: "p-cloud", status });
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
    expect(screen.getByRole("button", { name: /^Gym/ })).toHaveTextContent("Next on Dec 5, 2026");
    expect(screen.queryByRole("button", { name: "Confirm Gym" })).not.toBeInTheDocument();
  });

  it("keeps a proposal when saving fails", async () => {
    mocks.decide.mockRejectedValue(new Error("offline"));
    const { user } = renderCard(overview({ proposals: [found("cloud", "Cloud")] }));
    const confirm = await screen.findByRole("button", { name: "Confirm Cloud" });
    await user.click(confirm);
    await waitFor(() => expect(mocks.toastError).toHaveBeenCalledOnce());
    await waitFor(() => expect(mocks.get).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("button", { name: "Confirm Cloud" })).toBeEnabled();
  });

  it.each([
    ["active", "Pause", { status: "paused" }],
    ["active", "Mark as cancelled", { status: "cancelled" }],
    ["paused", "Resume", { status: "active" }],
    ["paused", "Mark as cancelled", { status: "cancelled" }],
    ["cancelled", "Resume", { status: "active" }],
  ] as const)("for one that is %s, offers: %s", async (status, action, patch) => {
    mocks.update.mockResolvedValue({});
    const { user } = renderCard(overview({ subscriptions: [view("gym", "Gym", { status })] }));
    if (status !== "active") await user.click(await screen.findByText("1 paused or cancelled"));
    const sheet = await openSheet(user, "Gym");
    expect(
      sheet.getByText("This only changes what Wealthfolio expects, nothing with the payee."),
    ).toBeInTheDocument();
    expect(sheet.queryByRole("button", { name: status === "active" ? "Resume" : "Pause" })).toBe(
      null,
    );
    await user.click(sheet.getByRole("button", { name: action }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.update).toHaveBeenCalledExactlyOnceWith("gym", patch);
  });

  it("saves a valid, changed amount, or the one the last payments agree on", async () => {
    mocks.update.mockRejectedValueOnce(new Error("offline")).mockResolvedValue({});
    const { user } = renderCard(
      overview({ subscriptions: [view("netflix", "Netflix", { newAmount: 13 })] }),
    );
    let sheet = await openSheet(user, "Netflix");
    expect(sheet.getByText("The last payments were about $13.00.")).toBeInTheDocument();
    expect(sheet.getByText("Last payment: $10.50 on Nov 5, 2026")).toBeInTheDocument();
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

  it("follows an amount changed elsewhere until it is edited", async () => {
    const at = (expectedAmount: number) =>
      overview({ subscriptions: [view("netflix", "Netflix", { expectedAmount })] });
    const { refresh, user } = renderCard(at(10), at(12), at(14));
    const sheet = await openSheet(user, "Netflix");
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
    expect(await screen.findByRole("button", { name: /Netflix/ })).toHaveTextContent(
      "This subscription is saved more than once.",
    );
    const sheet = await openSheet(user, "Netflix");
    expect(mocks.merge).not.toHaveBeenCalled();
    await user.click(sheet.getByRole("button", { name: "Merge" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(mocks.merge.mock.calls[0][0]).toBe("netflix");
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Netflix/ })).not.toHaveTextContent("more than"),
    );
  });
});
