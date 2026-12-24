import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import { PrivacyProvider } from "@/context/privacy-context";
import { fireEvent, render, screen, within } from "@/test/render";

import { SpendingAccounts } from "./spending-accounts";

const mocks = vi.hoisted(() => ({
  accounts: [] as Record<string, unknown>[],
  trackedIds: [] as string[],
  getAccountBalances: vi.fn(),
  accountOrder: [] as string[],
  accountGroupOrder: [] as string[],
  updateSettings: vi.fn(),
}));

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getAccountBalances: mocks.getAccountBalances,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: {
      baseCurrency: "USD",
      accountOrder: mocks.accountOrder,
      accountGroupOrder: mocks.accountGroupOrder,
    },
    updateSettings: mocks.updateSettings,
  }),
}));
vi.mock("@/hooks/use-haptic-feedback", () => ({
  useHapticFeedback: () => ({ triggerHaptic: vi.fn() }),
}));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: mocks.accounts, isLoading: false }),
}));
vi.mock("@/hooks/use-institutions", () => ({
  useBrokerLogos: () => new Map(),
  useInstitutionNames: () => ({ names: new Map(), isLoading: false }),
}));
vi.mock("../hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ accountIds: mocks.trackedIds, isLoading: false }),
}));

const account = (id: string, accountType: string, currency = "USD") => ({
  id,
  name: id,
  accountType,
  currency,
});
const balance = (
  accountId: string,
  totalValue: number,
  base = totalValue,
  status = "complete",
) => ({
  accountId,
  totalValue,
  totalValueBase: base,
  baseCurrency: "USD",
  valueStatus: status,
});

function renderAccounts() {
  return render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <PrivacyProvider>
        <MemoryRouter>
          <SpendingAccounts />
        </MemoryRouter>
      </PrivacyProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  localStorage.clear();
  mocks.accountOrder = [];
  mocks.accountGroupOrder = [];
  mocks.updateSettings.mockReset().mockResolvedValue(undefined);
  mocks.accounts = [
    account("Visa", "CREDIT_CARD"),
    account("Travel", "CREDIT_CARD", "CAD"),
    account("Checking", "CASH"),
    account("Savings", "CASH"),
    account("Not tracked", "CASH"),
  ];
  mocks.trackedIds = ["Visa", "Travel", "Checking", "Savings"];
  mocks.getAccountBalances
    .mockReset()
    .mockResolvedValue([
      balance("Visa", 45),
      balance("Travel", -900, -650),
      balance("Checking", 1000),
      balance("Savings", 500),
    ]);
});

const group = (name: RegExp) => screen.findByRole("button", { name });

it("keeps cards and bank accounts in two closed groups with their totals", async () => {
  renderAccounts();
  expect(await screen.findByText("$605.00")).toBeInTheDocument();
  expect(await group(/Credit cards/)).toHaveAttribute("aria-expanded", "false");
  expect(await group(/Credit cards/)).toHaveTextContent("Owed");
  expect(await group(/Bank accounts/)).toHaveTextContent("$1,500.00");
  expect(screen.queryByRole("link")).not.toBeInTheDocument();
  expect(mocks.getAccountBalances).toHaveBeenCalledWith(["Checking", "Savings", "Travel", "Visa"]);
});

it("opens a group onto its accounts, in their own currency, and remembers it", async () => {
  const { unmount } = renderAccounts();
  await screen.findByText("$605.00");
  fireEvent.click(await group(/Credit cards/));
  const travel = screen.getByRole("link", { name: /Travel/ });
  expect(travel).toHaveAttribute("href", "/accounts/Travel");
  expect(travel).toHaveTextContent("CA$900.00");
  expect(within(travel).getByText("Owed")).toBeInTheDocument();
  expect(screen.getByRole("link", { name: /Visa/ })).toHaveTextContent("In credit");

  unmount();
  renderAccounts();
  expect(await group(/Credit cards/)).toHaveAttribute("aria-expanded", "true");
});

it("shows the only account of a type itself", async () => {
  mocks.trackedIds = ["Travel", "Checking", "Savings"];
  renderAccounts();
  expect(await screen.findByRole("link", { name: /Travel/ })).toBeInTheDocument();
  expect(screen.queryByText("Credit cards")).not.toBeInTheDocument();
});

it("leaves out a group's total when a rate is missing", async () => {
  mocks.getAccountBalances.mockResolvedValue([
    balance("Visa", 45),
    balance("Travel", -900, 0, "unavailable"),
    balance("Checking", 1000),
    balance("Savings", 500),
  ]);
  renderAccounts();
  await screen.findByText("$1,500.00");
  const cards = await group(/Credit cards/);
  expect(cards).toHaveTextContent("2 accounts");
  expect(cards).not.toHaveTextContent("$");
  fireEvent.click(cards);
  expect(screen.getByRole("link", { name: /Travel/ })).toHaveTextContent("N/A");
});

it("does not call a card paid off before its balance is calculated", async () => {
  mocks.getAccountBalances.mockResolvedValue([balance("Visa", 0), balance("Checking", 1000)]);
  renderAccounts();
  const cards = await group(/Credit cards/);
  fireEvent.click(cards);
  const travel = screen.getByRole("link", { name: /Travel/ });
  expect(await within(travel).findByText("N/A")).toBeInTheDocument();
  expect(travel).not.toHaveTextContent("Paid off");
  expect(cards).not.toHaveTextContent("$");
  // An empty card that was calculated has a zero balance.
  expect(screen.getByRole("link", { name: /Visa/ })).toHaveTextContent("Paid off");
});

it("does not pass off balances it could not read as zero", async () => {
  mocks.trackedIds = ["Visa"];
  mocks.getAccountBalances.mockRejectedValue(new Error("offline"));
  renderAccounts();
  const visa = await screen.findByRole("link", { name: /Visa/ });
  expect(await within(visa).findByText("N/A")).toBeInTheDocument();
  expect(visa).not.toHaveTextContent("Paid off");
});

const rowNames = () =>
  screen.getAllByRole("link").map((link) => link.getAttribute("href")?.replace("/accounts/", ""));

it.each([
  ["value", ["Checking", "Visa"]],
  ["name", ["Checking", "Visa"]],
  ["custom", ["Visa", "Checking"]],
])("lists the accounts when each type has one, by the %s sort", async (sorting, expected) => {
  localStorage.setItem("spending-accounts-sort-by", JSON.stringify(sorting));
  mocks.trackedIds = ["Visa", "Checking"];
  mocks.accountOrder = ["Visa", "Checking"];
  renderAccounts();
  await screen.findByText("$1,000.00");
  expect(rowNames()).toEqual(expected);
  fireEvent.click(screen.getByRole("button", { name: "Group and sort accounts" }));
  expect(await screen.findByRole("button", { name: "Reorder accounts…" })).toBeInTheDocument();
});

it("lets a type with one account be reordered with the groups", async () => {
  mocks.trackedIds = ["Visa", "Checking", "Savings"];
  renderAccounts();
  await screen.findByText("$1,500.00");
  fireEvent.click(screen.getByRole("button", { name: "Group and sort accounts" }));
  fireEvent.click(await screen.findByRole("button", { name: "Reorder groups…" }));
  fireEvent.click(await screen.findByRole("button", { name: "Move Visa up" }));
  fireEvent.click(screen.getByRole("button", { name: "Done" }));

  await vi.waitFor(() =>
    expect(mocks.updateSettings).toHaveBeenCalledWith({
      accountGroupOrder: ["type:CREDIT_CARD", "type:CASH"],
    }),
  );
});

const groupNames = () =>
  screen
    .getAllByRole("button", { name: /^(Credit cards|Bank accounts)/ })
    .map((button) => /^(Credit cards|Bank accounts)/.exec(button.textContent ?? "")?.[0]);

it.each([
  ["name", ["Bank accounts", "Credit cards"]],
  ["custom", ["Credit cards", "Bank accounts"]],
])("sorts the groups by %s, apart from the accounts", async (groupSorting, expected) => {
  localStorage.setItem("spending-accounts-group-sort-by", JSON.stringify(groupSorting));
  mocks.accountGroupOrder = ["inst:bank", "type:CREDIT_CARD", "type:CASH"];
  renderAccounts();
  await screen.findByText("$1,500.00");
  expect(groupNames()).toEqual(expected);
});

it("saves the order of the groups on screen and keeps the others in place", async () => {
  mocks.accountGroupOrder = ["type:CASH", "inst:bank", "type:CREDIT_CARD"];
  localStorage.setItem("spending-accounts-group-sort-by", JSON.stringify("name"));
  renderAccounts();
  await screen.findByText("$1,500.00");
  fireEvent.click(screen.getByRole("button", { name: "Group and sort accounts" }));
  fireEvent.click(await screen.findByRole("button", { name: "Reorder groups…" }));
  fireEvent.click(await screen.findByRole("button", { name: "Move Credit cards up" }));
  fireEvent.click(screen.getByRole("button", { name: "Done" }));

  await vi.waitFor(() =>
    expect(mocks.updateSettings).toHaveBeenCalledWith({
      accountGroupOrder: ["type:CREDIT_CARD", "inst:bank", "type:CASH"],
    }),
  );
  expect(localStorage.getItem("spending-accounts-group-sort-by")).toBe(JSON.stringify("custom"));
});

it("offers the groups' sort when grouped and the accounts' sort when not", async () => {
  localStorage.setItem("spending-accounts-sort-by", JSON.stringify("name"));
  renderAccounts();
  await screen.findByText("$1,500.00");
  fireEvent.click(screen.getByRole("button", { name: "Group and sort accounts" }));
  const sortBy = (name: string) =>
    within(screen.getByRole("group", { name: "Sort by" })).getByRole("button", { name });
  expect(await screen.findByRole("button", { name: "Reorder groups…" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reorder accounts…" })).toBeNull();
  // Groups keep their own sort, by value until the user picks another.
  expect(sortBy("Total Value")).toHaveAttribute("aria-pressed", "true");

  fireEvent.click(screen.getByRole("button", { name: "None" }));
  expect(await screen.findByRole("button", { name: "Reorder accounts…" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reorder groups…" })).toBeNull();
  expect(sortBy("Name")).toHaveAttribute("aria-pressed", "true");
});

it("offers the accounts' sort when the grouping leaves every account on its own", async () => {
  localStorage.setItem("spending-accounts-group-by", JSON.stringify("group"));
  renderAccounts();
  await screen.findByText("$1,000.00");
  fireEvent.click(screen.getByRole("button", { name: "Group and sort accounts" }));
  expect(await screen.findByRole("button", { name: "Reorder accounts…" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reorder groups…" })).toBeNull();
});

it("lists every account when not grouped", async () => {
  localStorage.setItem("spending-accounts-group-by", JSON.stringify("none"));
  renderAccounts();
  expect(await screen.findAllByRole("link")).toHaveLength(4);
});

it("shows nothing without a tracked account", () => {
  mocks.trackedIds = [];
  renderAccounts();
  expect(screen.queryByTestId("spending-accounts")).not.toBeInTheDocument();
});
