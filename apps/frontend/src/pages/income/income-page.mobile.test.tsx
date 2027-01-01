import { useAccountScopeStore } from "@/lib/account-scope-store";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import IncomePage from "./income-page";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { IncomeReport } from "@/lib/types";
import { testIncomeReport } from "./test-income-report";

const mocks = vi.hoisted(() => ({ getIncomeReport: vi.fn() }));
vi.mock("@/adapters", () => ({ getIncomeReport: mocks.getIncomeReport }));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: "UTC" } }),
}));
vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));
vi.mock("@/hooks", () => ({ useIsMobileViewport: () => true }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    accounts: [
      { id: "a", name: "Brokerage", currency: "USD" },
      { id: "b", name: "TFSA", currency: "USD" },
    ],
  }),
}));
vi.mock("@/hooks/use-portfolios", () => ({
  usePortfolios: () => ({ data: [{ id: "p", name: "Retirement" }] }),
}));

const initialState = useAccountScopeStore.getState();

async function openMobileSelector() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  const { container } = render(
    <QueryClientProvider client={client}>
      <IncomePage />
    </QueryClientProvider>,
  );
  const toolbar = container.querySelector<HTMLElement>(".md\\:hidden")!;
  await userEvent.click(within(toolbar).getByRole("combobox"));
  return within(screen.getByRole("dialog"));
}

function expectChecked(option: HTMLElement) {
  expect(option.querySelector(".opacity-100")).toBeInTheDocument();
}

describe("IncomePage mobile account scope", () => {
  beforeEach(() => {
    useAccountScopeStore.setState(initialState, true);
    mocks.getIncomeReport.mockResolvedValue(testIncomeReport({ holdings: [], months: [] }));
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.scrollIntoView = vi.fn();
  });
  afterEach(() => vi.unstubAllGlobals());

  it("shows imported members and edits them without discarding the other selection", async () => {
    useAccountScopeStore.getState().setScope({ type: "accounts", accountIds: ["a", "b"] });
    const sheet = await openMobileSelector();
    expectChecked(sheet.getByRole("option", { name: /Brokerage/ }));
    expectChecked(sheet.getByRole("option", { name: /TFSA/ }));

    await userEvent.click(sheet.getByRole("option", { name: /Brokerage/ }));
    expect(useAccountScopeStore.getState().scope).toEqual({ type: "account", accountId: "b" });
    expectChecked(sheet.getByRole("option", { name: /TFSA/ }));

    await userEvent.click(sheet.getByRole("option", { name: /TFSA/ }));
    expect(useAccountScopeStore.getState().scope).toEqual({ type: "all" });
    expectChecked(sheet.getByRole("option", { name: /All Accounts/ }));
  });

  it("retains portfolio selection and can switch back to accounts", async () => {
    useAccountScopeStore.getState().setScope({ type: "portfolio", portfolioId: "p" });
    const sheet = await openMobileSelector();
    expectChecked(sheet.getByRole("option", { name: /Retirement/ }));
    await userEvent.click(sheet.getByRole("option", { name: /Brokerage/ }));
    expect(useAccountScopeStore.getState().scope).toEqual({ type: "account", accountId: "a" });
    expectChecked(sheet.getByRole("option", { name: /Brokerage/ }));
  });

  it("keeps the selector open while a new scope loads and transitions to populated income", async () => {
    let resolveIncome!: (value: IncomeReport) => void;
    mocks.getIncomeReport.mockReturnValue(
      new Promise<IncomeReport>((resolve) => {
        resolveIncome = resolve;
      }),
    );
    useAccountScopeStore.getState().setScope({ type: "accounts", accountIds: ["a", "b"] });
    const sheet = await openMobileSelector();
    const dialog = screen.getByRole("dialog");
    await userEvent.click(sheet.getByRole("option", { name: /Brokerage/ }));
    await waitFor(() =>
      expect(mocks.getIncomeReport).toHaveBeenCalledWith(
        { type: "account", accountId: "b" },
        expect.any(String),
        undefined,
      ),
    );
    expect(screen.getByRole("dialog")).toBe(dialog);
    expectChecked(sheet.getByRole("option", { name: /TFSA/ }));
    await act(async () => resolveIncome(testIncomeReport()));
    await waitFor(() => expect(screen.getByText("Received, last 12 months")).toBeInTheDocument());
    expect(screen.getByRole("dialog")).toBe(dialog);
    expectChecked(sheet.getByRole("option", { name: /TFSA/ }));
  });

  it("keeps the selector available when a selected scope fails to load", async () => {
    mocks.getIncomeReport.mockRejectedValue(new Error("offline"));
    const sheet = await openMobileSelector();
    const dialog = screen.getByRole("dialog");
    await userEvent.click(sheet.getByRole("option", { name: /Brokerage/ }));
    await screen.findByText(/offline/);
    expect(screen.getByRole("dialog")).toBe(dialog);
    expectChecked(sheet.getByRole("option", { name: /Brokerage/ }));
  });
});
