import type { Account, AccountScope, PortfolioWithAccounts } from "@/lib/types";
import { render, screen } from "@testing-library/react";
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
});
