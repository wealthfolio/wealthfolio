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
}));

vi.mock("@/adapters", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/adapters")>()),
  getAccountBalances: mocks.getAccountBalances,
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "USD", accountOrder: [] },
    updateSettings: vi.fn(),
  }),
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
  fxRateToBase: base ? 1 : 0,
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
  ]);
  renderAccounts();
  await screen.findAllByText("$0.00");
  const cards = await group(/Credit cards/);
  expect(cards).toHaveTextContent("2 accounts");
  expect(cards).not.toHaveTextContent("$");
  fireEvent.click(cards);
  expect(screen.getByRole("link", { name: /Travel/ })).toHaveTextContent("CA$900.00");
});

it("does not pass off balances it could not read as zero", async () => {
  mocks.trackedIds = ["Visa"];
  mocks.getAccountBalances.mockRejectedValue(new Error("offline"));
  renderAccounts();
  const visa = await screen.findByRole("link", { name: /Visa/ });
  expect(await within(visa).findByText("N/A")).toBeInTheDocument();
  expect(visa).not.toHaveTextContent("Paid off");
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
