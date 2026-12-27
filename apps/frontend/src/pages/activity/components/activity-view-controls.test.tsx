import type { Account, AccountScope, PortfolioWithAccounts } from "@/lib/types";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { ActivityViewControls } from "./activity-view-controls";

vi.mock("@/features/spending/components/date-range-filter", () => ({
  DateRangeFilter: () => <div data-testid="date-range-filter" />,
}));

vi.mock("@wealthfolio/ui", async (importOriginal) => ({
  AnimatedToggleGroup: () => <div data-testid="view-toggle" />,
  Button: ({
    children,
    onClick,
  }: {
    children: ReactNode;
    onClick?: () => void;
    className?: string;
    size?: string;
    variant?: string;
  }) => <button onClick={onClick}>{children}</button>,
  FacetedFilter: (await importOriginal<typeof import("@wealthfolio/ui")>()).FacetedFilter,
  FacetedSearchInput: ({
    value,
    onChange,
    placeholder,
  }: {
    value: string;
    onChange: (value: string) => void;
    placeholder?: string;
  }) => (
    <input
      aria-label="Search"
      value={value}
      placeholder={placeholder}
      onChange={(event) => onChange(event.target.value)}
    />
  ),
  Icons: {
    Close: () => <span data-testid="close-icon" />,
  },
}));

// The filter menu's command list measures and scrolls itself; jsdom does neither.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as typeof ResizeObserver;
HTMLElement.prototype.scrollIntoView ??= () => undefined;

const accounts = [
  {
    id: "acc_1",
    name: "Brokerage",
    currency: "USD",
  } as Account,
];

const accountScope: AccountScope = { type: "all" };
const portfolios: PortfolioWithAccounts[] = [];
const symbolOptions = [
  { value: "id-apple", label: "AAPL · Apple Inc.", badgeLabel: "AAPL" },
  { value: "id-shop-1", label: "SHOP · Shopify Inc.", badgeLabel: "SHOP" },
  { value: "id-shop-2", label: "SHOP · Shopify Inc.", badgeLabel: "SHOP" },
];

function renderSymbolFilter(selectedAssetIds: string[], options = symbolOptions) {
  const onAssetIdsChange = vi.fn();
  const onResetFilters = vi.fn();
  render(
    <ActivityViewControls
      accounts={accounts}
      portfolios={portfolios}
      searchQuery=""
      onSearchQueryChange={vi.fn()}
      accountScope={accountScope}
      onAccountScopeChange={vi.fn()}
      selectedActivityTypes={[]}
      onActivityTypesChange={vi.fn()}
      symbolOptions={options}
      selectedAssetIds={selectedAssetIds}
      onAssetIdsChange={onAssetIdsChange}
      selectedInstrumentTypes={[]}
      onInstrumentTypesChange={vi.fn()}
      statusFilter="all"
      onStatusFilterChange={vi.fn()}
      dateRange={undefined}
      onDateRangeChange={vi.fn()}
      onResetFilters={onResetFilters}
      viewMode="table"
      onViewModeChange={vi.fn()}
      isFetching={false}
    />,
  );
  return { onAssetIdsChange, onResetFilters };
}

describe("ActivityViewControls", () => {
  it("resets filters through the parent reset handler", async () => {
    const user = userEvent.setup();
    const onSearchQueryChange = vi.fn();
    const onAccountScopeChange = vi.fn();
    const onActivityTypesChange = vi.fn();
    const onInstrumentTypesChange = vi.fn();
    const onStatusFilterChange = vi.fn();
    const onDateRangeChange = vi.fn();
    const onResetFilters = vi.fn();

    render(
      <ActivityViewControls
        accounts={accounts}
        portfolios={portfolios}
        searchQuery=""
        onSearchQueryChange={onSearchQueryChange}
        accountScope={accountScope}
        onAccountScopeChange={onAccountScopeChange}
        selectedActivityTypes={[]}
        onActivityTypesChange={onActivityTypesChange}
        symbolOptions={symbolOptions}
        selectedAssetIds={[]}
        onAssetIdsChange={vi.fn()}
        selectedInstrumentTypes={[]}
        onInstrumentTypesChange={onInstrumentTypesChange}
        statusFilter="pending"
        onStatusFilterChange={onStatusFilterChange}
        dateRange={undefined}
        onDateRangeChange={onDateRangeChange}
        onResetFilters={onResetFilters}
        viewMode="table"
        onViewModeChange={vi.fn()}
        isFetching={false}
      />,
    );

    await user.click(screen.getByRole("button", { name: /reset/i }));

    expect(screen.getByRole("textbox", { name: "Search" })).toHaveAttribute(
      "placeholder",
      "Search...",
    );
    expect(onResetFilters).toHaveBeenCalledTimes(1);
    expect(onSearchQueryChange).not.toHaveBeenCalled();
    expect(onAccountScopeChange).not.toHaveBeenCalled();
    expect(onActivityTypesChange).not.toHaveBeenCalled();
    expect(onInstrumentTypesChange).not.toHaveBeenCalled();
    expect(onStatusFilterChange).not.toHaveBeenCalled();
    expect(onDateRangeChange).not.toHaveBeenCalled();
  });

  it.each([
    ["Reviewed", "validated"],
    ["All Activities", "all"],
    ["Needs Review", "all"],
  ])("with Needs Review selected, choosing %s sets the status to %s", async (option, status) => {
    const user = userEvent.setup();
    const onStatusFilterChange = vi.fn();

    render(
      <ActivityViewControls
        accounts={accounts}
        portfolios={portfolios}
        searchQuery=""
        onSearchQueryChange={vi.fn()}
        accountScope={accountScope}
        onAccountScopeChange={vi.fn()}
        selectedActivityTypes={[]}
        onActivityTypesChange={vi.fn()}
        symbolOptions={symbolOptions}
        selectedAssetIds={[]}
        onAssetIdsChange={vi.fn()}
        selectedInstrumentTypes={[]}
        onInstrumentTypesChange={vi.fn()}
        statusFilter="pending"
        onStatusFilterChange={onStatusFilterChange}
        dateRange={undefined}
        onDateRangeChange={vi.fn()}
        onResetFilters={vi.fn()}
        viewMode="table"
        onViewModeChange={vi.fn()}
        isFetching={false}
      />,
    );

    await user.click(screen.getByRole("button", { name: /status/i }));
    await user.click(await screen.findByRole("option", { name: option }));

    expect(onStatusFilterChange).toHaveBeenCalledExactlyOnceWith(status);
  });

  it("places Symbol between Account and Type", () => {
    renderSymbolFilter([]);

    const names = screen.getAllByRole("button").map((button) => button.textContent);
    expect(names.slice(1, 4)).toEqual(["Account", "Symbol", "Type"]);
  });

  it("adds the chosen symbol to the selected ones by asset id", async () => {
    const user = userEvent.setup();
    const { onAssetIdsChange } = renderSymbolFilter(["id-shop-1"]);

    await user.click(screen.getByRole("button", { name: /symbol/i }));
    await user.type(await screen.findByPlaceholderText("Symbol"), "appl");
    await user.click(screen.getByRole("option", { name: "AAPL · Apple Inc." }));

    expect(onAssetIdsChange).toHaveBeenCalledExactlyOnceWith(["id-shop-1", "id-apple"]);
  });

  it("puts the best match first when one search replaces another", async () => {
    const user = userEvent.setup();
    renderSymbolFilter(
      [],
      [
        { value: "id-amd", label: "AMD · Advanced Micro Devices, Inc. Voo", badgeLabel: "AMD" },
        { value: "id-twin", label: "TWIN · Twin Industries", badgeLabel: "TWIN" },
        { value: "id-voo", label: "VOO · Vanguard S&P 500 ETF", badgeLabel: "VOO" },
      ],
    );

    await user.click(screen.getByRole("button", { name: /symbol/i }));
    const search = await screen.findByPlaceholderText("Symbol");
    fireEvent.change(search, { target: { value: "twin" } });
    fireEvent.change(search, { target: { value: "voo" } });

    const options = screen.getAllByRole("option");
    expect(options[0]).toHaveTextContent("VOO · Vanguard S&P 500 ETF");
    expect(options[0]).toHaveAttribute("aria-selected", "true");
  });

  it("searches labels, not asset ids", async () => {
    const user = userEvent.setup();
    renderSymbolFilter([]);

    await user.click(screen.getByRole("button", { name: /symbol/i }));
    await user.type(await screen.findByPlaceholderText("Symbol"), "id-");

    expect(screen.queryByRole("option")).not.toBeInTheDocument();
  });

  it("reaches both of two same-named symbols from the keyboard", async () => {
    const user = userEvent.setup();
    const { onAssetIdsChange } = renderSymbolFilter([]);

    await user.click(screen.getByRole("button", { name: /symbol/i }));
    await user.type(await screen.findByPlaceholderText("Symbol"), "shop{ArrowDown}{Enter}");

    expect(onAssetIdsChange).toHaveBeenCalledExactlyOnceWith(["id-shop-2"]);
  });

  it("offers the reset when only a symbol is selected", async () => {
    const user = userEvent.setup();
    const { onResetFilters } = renderSymbolFilter(["id-apple"]);

    await user.click(screen.getByRole("button", { name: /reset/i }));

    expect(onResetFilters).toHaveBeenCalledTimes(1);
  });
});
