import type { TrackedItem } from "@/lib/types";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { AccountPicker, AddChartPicker, ComparisonPicker } from "./comparison-picker";

// cmdk measures its list and scrolls the active row into view.
if (typeof ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as typeof ResizeObserver;
}
if (!HTMLElement.prototype.scrollIntoView) {
  HTMLElement.prototype.scrollIntoView = () => {};
}

const mocks = vi.hoisted(() => ({ searchTicker: vi.fn() }));
vi.mock("@/adapters", () => ({ searchTicker: mocks.searchTicker }));
vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({
    accounts: [
      {
        id: "a",
        name: "Brokerage",
        accountType: "SECURITIES",
        currency: "USD",
        isActive: true,
      },
    ],
  }),
}));
vi.mock("@/hooks/use-portfolios", () => ({ usePortfolios: () => ({ data: [] }) }));

/** Opens the add button's menu and chooses a kind of card. */
async function chooseKind(name: string) {
  await userEvent.click(screen.getByRole("button", { name: "Add chart" }));
  await userEvent.click(await screen.findByRole("menuitem", { name }));
}

function wrap(children: ReactNode) {
  return render(<QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>);
}

describe("ComparisonPicker", () => {
  it("toggles items without closing and clears the search after a pick", async () => {
    const onToggle = vi.fn();
    wrap(
      <ComparisonPicker
        selectedIds={new Set(["a"])}
        onToggle={onToggle}
        suggestions={[]}
        isMobile={false}
      />,
    );
    await userEvent.click(screen.getByRole("button", { name: "Add to chart" }));
    expect(screen.getByRole("option", { name: /Brokerage/ })).toHaveAttribute(
      "aria-checked",
      "true",
    );

    const search = screen.getByPlaceholderText("Search accounts and benchmarks...");
    await userEvent.type(search, "Nasdaq");
    await userEvent.click(screen.getByRole("option", { name: /Nasdaq 100/ }));

    expect(onToggle).toHaveBeenCalledWith({ id: "^NDX", type: "symbol", name: "Nasdaq 100" });
    expect(search).toHaveValue("");
    expect(screen.getByRole("option", { name: /Brokerage/ })).toBeInTheDocument();
  });
});

describe("AddChartPicker", () => {
  it("adds the picked items, and adds nothing when closed without adding", async () => {
    const onAdd = vi.fn();
    wrap(<AddChartPicker onAdd={onAdd} suggestions={[]} isMobile={false} />);

    await chooseKind("Comparison chart");
    await userEvent.click(screen.getByRole("option", { name: /Brokerage/ }));
    await userEvent.keyboard("{Escape}");
    expect(onAdd).not.toHaveBeenCalled();

    await chooseKind("Comparison chart");
    // The earlier pick was dropped with the closed picker.
    expect(screen.getByRole("option", { name: /Brokerage/ })).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await userEvent.click(screen.getByRole("option", { name: /Brokerage/ }));
    await userEvent.click(screen.getByRole("option", { name: /^S&P 500/ }));
    const addButtons = screen.getAllByRole("button", { name: "Add chart" });
    await userEvent.click(addButtons[addButtons.length - 1]);

    const added: TrackedItem[] = onAdd.mock.calls[0][0];
    expect(added.map((item) => item.id)).toEqual(["a", "^GSPC"]);
    expect(onAdd.mock.calls[0][1]).toBe("comparison");
  });

  it("adds a monthly card with the one account picked, from accounts only", async () => {
    const onAdd = vi.fn();
    wrap(<AddChartPicker onAdd={onAdd} suggestions={[]} isMobile={false} />);

    await chooseKind("Monthly returns");
    expect(screen.queryByRole("option", { name: /^S&P 500/ })).toBeNull();
    await userEvent.click(screen.getByRole("option", { name: /Brokerage/ }));

    expect(onAdd).toHaveBeenCalledWith([expect.objectContaining({ id: "a" })], "monthly");
  });
});

describe("AccountPicker", () => {
  it("changes the account and closes", async () => {
    const onSelect = vi.fn();
    const allPortfolio: TrackedItem = {
      id: "portfolio:all",
      type: "account",
      name: "All Portfolio",
      accountScope: { type: "all" },
    };
    wrap(<AccountPicker item={allPortfolio} onSelect={onSelect} isMobile={false} />);

    await userEvent.click(screen.getByRole("button", { name: /^Change account/ }));
    expect(screen.queryByRole("option", { name: /^S&P 500/ })).toBeNull();
    await userEvent.click(screen.getByRole("option", { name: /Brokerage/ }));

    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: "a" }));
    expect(screen.queryByRole("option", { name: /Brokerage/ })).toBeNull();
  });
});
