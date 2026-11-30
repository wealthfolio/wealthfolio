import { act, render, screen, waitFor, within } from "@/test/render";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, expect, it, vi } from "vitest";

import type { Payee, PayeeUsage } from "@/features/spending/types/payee";
import { QueryKeys } from "@/lib/query-keys";
import SpendingPayeesPage from "./spending-payees-page";

const mocks = vi.hoisted(() => ({
  payees: [] as unknown[],
  usage: vi.fn(),
  createPayee: vi.fn(),
  updatePayee: vi.fn(),
  mergePayee: vi.fn(),
  deletePayee: vi.fn(),
}));
vi.mock("@/features/spending/adapters/payees", () => ({
  listPayees: () => Promise.resolve(mocks.payees),
  getPayeeUsage: () => mocks.usage(),
  listPayeeBrands: () =>
    Promise.resolve([
      { key: "netflix", name: "Netflix", logo: "NFLX" },
      { key: "ikea", name: "IKEA" },
    ]),
  createPayee: mocks.createPayee,
  updatePayee: mocks.updatePayee,
  mergePayee: mocks.mergePayee,
  deletePayee: mocks.deletePayee,
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ isEnabled: true, isLoading: false }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { baseCurrency: "USD" } }),
}));
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

const payee = (id: string, name: string, more: Partial<Payee> = {}): Payee => ({
  id,
  name,
  mergedIds: [],
  ...more,
});
const usageOf = (payeeId: string, transactionCount: number): PayeeUsage => ({
  payeeId,
  transactionCount,
  spent: 120,
  income: 15,
  lastDate: "2026-11-03T12:00:00Z",
  importedNames: ["NFLX*SUB 866", "NETFLIX.COM"],
  missingRates: true,
});

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const invalidate = vi.spyOn(client, "invalidateQueries");
  const refresh = () =>
    act(() => client.refetchQueries({ queryKey: [QueryKeys.SPENDING_PAYEES], exact: true }));
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <SpendingPayeesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  const refreshed = () =>
    new Set(invalidate.mock.calls.map(([filters]) => filters?.queryKey?.[0] as string));
  return { user: userEvent.setup(), refreshed, refresh };
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  mocks.payees = [
    payee("p-1", "Netflix", { brandKey: "netflix", brandLogo: "NFLX", mergedIds: ["p-old"] }),
    payee("p-2", "Corner Cafe", { icon: "Coffee", color: "#ef4444" }),
  ];
  mocks.usage.mockResolvedValue([usageOf("p-1", 12)]);
  for (const fn of [mocks.createPayee, mocks.updatePayee, mocks.mergePayee, mocks.deletePayee]) {
    fn.mockResolvedValue(undefined);
  }
});

it("lists payees by name with their totals, and shows one with its details", async () => {
  const { user } = renderPage();
  const row = await screen.findByRole("button", { name: /Netflix/ });
  await waitFor(() => expect(row).toHaveTextContent("12 transactions"));
  expect(row).toHaveTextContent("$120.00");
  expect(row).toHaveTextContent("+$15.00");
  const names = screen.getAllByRole("button").map((button) => button.textContent);
  expect(names.findIndex((name) => name?.includes("Corner Cafe"))).toBeLessThan(
    names.findIndex((name) => name?.includes("12 transactions")),
  );

  await user.type(screen.getByRole("searchbox"), "net");
  expect(screen.queryByText("Corner Cafe")).not.toBeInTheDocument();
  await user.click(row);
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByText("NFLX*SUB 866")).toBeInTheDocument();
  expect(sheet.getByText("Amounts without an exchange rate are left out.")).toBeInTheDocument();
  expect(sheet.getByRole("link", { name: "View transactions" })).toHaveAttribute(
    "href",
    "/activities?tab=spending&payees=p-1",
  );
  expect(sheet.getByRole("link", { name: "View insights" })).toHaveAttribute(
    "href",
    "/insights?tab=spending&stage=where&payees=p-1",
  );
});

it("hides the amounts in privacy mode", async () => {
  localStorage.setItem("privacy-settings", "true");
  const first = renderPage();
  const row = await screen.findByRole("button", { name: /Netflix/ });
  await waitFor(() => expect(row).toHaveTextContent("••••"));
  expect(document.body).not.toHaveTextContent("120");
  await first.user.click(row);
  await screen.findByRole("dialog");
  expect(document.body).not.toHaveTextContent("120");
});

it("works without the totals", async () => {
  mocks.usage.mockRejectedValue(new Error("offline"));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByLabelText("Name")).toHaveValue("Netflix");
  expect(sheet.queryByText("No transactions yet.")).not.toBeInTheDocument();
  expect(sheet.getByRole("link", { name: "View transactions" })).toBeInTheDocument();
});

it("says a payee has no transactions once it is known", async () => {
  let load: (usage: PayeeUsage[]) => void = () => undefined;
  mocks.usage.mockReturnValue(new Promise((resolve) => (load = resolve)));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.queryByText("No transactions yet.")).not.toBeInTheDocument();
  await act(async () => load([usageOf("p-1", 12)]));
  expect(await sheet.findByText("No transactions yet.")).toBeInTheDocument();
  expect(sheet.queryByRole("link", { name: "View transactions" })).not.toBeInTheDocument();
});

it("keeps a name changed elsewhere while the payee is open", async () => {
  const { user, refresh } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  await user.click(sheet.getByRole("button", { name: "Clear color" }));
  mocks.payees = [payee("p-2", "Corner Cafe Paris", { icon: "Coffee", color: "#ef4444" })];
  await refresh();
  expect(await sheet.findByText("Corner Cafe Paris")).toBeInTheDocument();
  await user.click(sheet.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(mocks.updatePayee).toHaveBeenCalledExactlyOnceWith("p-2", { color: null }),
  );
});

it("saves only what changed, and refreshes what shows payees", async () => {
  const { user, refreshed } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const sheet = within(await screen.findByRole("dialog"));
  expect(sheet.getByRole("button", { name: "Save" })).toBeDisabled();

  await user.click(sheet.getByRole("button", { name: "Clear color" }));
  await user.click(sheet.getByRole("button", { name: /^Brand/ }));
  await user.click(await screen.findByText("IKEA"));
  await user.click(sheet.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.updatePayee).toHaveBeenCalledExactlyOnceWith("p-2", {
    color: null,
    brandKey: "ikea",
  });
  expect(refreshed()).toEqual(
    new Set([
      QueryKeys.SPENDING_PAYEES,
      QueryKeys.SPENDING_SUBSCRIPTIONS,
      QueryKeys.SPENDING_TRANSACTIONS,
      QueryKeys.SPENDING_INSIGHT,
      QueryKeys.SPENDING_REPORT,
      QueryKeys.SPENDING_BUDGET,
      QueryKeys.SPENDING_EVENTS,
    ]),
  );
});

it("keeps the sheet open when a save fails", async () => {
  mocks.updatePayee.mockRejectedValue(new Error("taken"));
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  await user.type(await screen.findByLabelText("Name"), " 2");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mocks.updatePayee).toHaveBeenCalledOnce());
  expect(screen.getByLabelText("Name")).toHaveValue("Corner Cafe 2");
});

it("offers to merge instead of taking another payee's name", async () => {
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Corner Cafe/ }));
  const name = await screen.findByLabelText("Name");
  await user.clear(name);
  await user.type(name, " NETFLIX ");
  expect(screen.getByRole("alert")).toHaveTextContent("Another payee already has this name.");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

  await user.click(screen.getByRole("button", { name: "Merge with it" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText("Merge Corner Cafe")).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  expect(mocks.mergePayee).toHaveBeenCalledExactlyOnceWith("p-2", "p-1");
  expect(mocks.updatePayee).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("suggests merging payees of one brand into the more used one", async () => {
  mocks.payees = [...mocks.payees, payee("p-3", "Netflix Intl", { brandKey: "netflix" })];
  const { user } = renderPage();
  const suggestion = within(
    await screen.findByRole("region", { name: "These may be the same payee" }),
  );
  await waitFor(() =>
    expect(suggestion.getByRole("button", { name: "Merge Netflix Intl" })).toBeInTheDocument(),
  );
  await user.click(suggestion.getByRole("button", { name: "Merge Netflix Intl" }));
  const dialog = within(await screen.findByRole("alertdialog"));

  // It cannot be merged into itself.
  await user.click(dialog.getByRole("button", { name: /Merge into|Netflix$/ }));
  const options = (await screen.findAllByRole("option")).map((option) => option.textContent);
  expect(options.some((option) => option?.includes("Netflix Intl"))).toBe(false);
  await user.click(screen.getByRole("option", { name: /Corner Cafe/ }));
  await user.click(dialog.getByRole("button", { name: "Merge" }));
  await waitFor(() => expect(mocks.mergePayee).toHaveBeenCalledWith("p-3", "p-2"));
});

it("says what a delete leaves, and deletes", async () => {
  const { user } = renderPage();
  await user.click(await screen.findByRole("button", { name: /Netflix/ }));
  await user.click(await screen.findByRole("button", { name: "Delete" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText("The payee merged into it is deleted too.")).toBeInTheDocument();
  expect(dialog.getByText("A later import can add it again.")).toBeInTheDocument();
  await user.click(dialog.getByRole("button", { name: "Delete" }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  expect(mocks.deletePayee.mock.calls[0][0]).toBe("p-1");
});

it("adds a payee, but not one with a name already used", async () => {
  mocks.payees = [];
  const { user } = renderPage();
  await screen.findByText("No payees yet.");
  await user.click(screen.getByRole("button", { name: "Add payee" }));
  const sheet = within(await screen.findByRole("dialog"));
  await user.type(sheet.getByLabelText("Name"), " Dentist ");
  await user.click(sheet.getByRole("button", { name: "Add payee" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  expect(mocks.createPayee.mock.calls[0][0]).toEqual({ name: "Dentist", icon: null, color: null });
});
