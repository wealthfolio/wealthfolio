import { render, screen } from "@/test/render";
import type { ListDisplayOption } from "@/components/view-menu";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import enCommon from "@/i18n/locales/en/common.json";

import type { NetSummary } from "../types/cash-activity";
import type { AmountRange } from "./amount-range-filter";
import { TransactionsFilterBar } from "./transactions-filter-bar";

const EMPTY: NetSummary = { byCurrency: [], converted: null };

function net(
  byCurrency: NetSummary["byCurrency"],
  converted?: NetSummary["converted"],
): NetSummary {
  return { byCurrency, converted: converted ?? null };
}

function renderBar(
  nets: { selectedNet?: NetSummary; filteredNet?: NetSummary | null },
  overrides: {
    isMobile?: boolean;
    selectedFlows?: Set<string>;
    displayOptions?: ListDisplayOption[];
    amountRange?: AmountRange;
    singleAccount?: boolean;
    selection?: React.ComponentProps<typeof TransactionsFilterBar>["selection"];
  } = {},
) {
  return render(
    <TransactionsFilterBar
      searchInput=""
      onSearchInputChange={vi.fn()}
      statusFilter="all"
      onStatusFilterChange={vi.fn()}
      dateRange={undefined}
      onDateRangeChange={vi.fn()}
      selectedAccounts={new Set()}
      onAccountsChange={vi.fn()}
      selectedTypes={new Set()}
      onTypesChange={vi.fn()}
      selectedCategories={new Set()}
      onCategoriesChange={vi.fn()}
      selectedSubcategories={new Set()}
      onSubcategoriesChange={vi.fn()}
      selectedEvents={new Set()}
      onEventsChange={vi.fn()}
      selectedPayees={new Set()}
      onPayeesChange={vi.fn()}
      selectedFlows={overrides.selectedFlows ?? new Set()}
      onFlowsChange={vi.fn()}
      payeeOptions={[]}
      amountRange={overrides.amountRange ?? { min: null, max: null }}
      onAmountRangeChange={vi.fn()}
      baseCurrency="CZK"
      accountOptions={[]}
      typeOptions={[]}
      categoryOptions={[]}
      subcategoryOptions={[]}
      eventOptions={[]}
      hasEvents={false}
      filtersActive={false}
      onClearAll={vi.fn()}
      visibleCount={2}
      totalCount={2}
      selectedNet={nets.selectedNet ?? EMPTY}
      filteredNet={nets.filteredNet ?? null}
      isRefreshing={false}
      isMobile={overrides.isMobile}
      displayOptions={overrides.displayOptions}
      singleAccount={overrides.singleAccount}
      selection={overrides.selection}
    />,
  );
}

describe("TransactionsFilterBar on a phone", () => {
  it("turns selecting on from beside the filter button", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    renderBar({}, { isMobile: true, selection: { active: false, disabled: false, onToggle } });

    const select = screen.getByRole("button", { name: "Select" });
    expect(select).toHaveAttribute("aria-pressed", "false");
    await user.click(select);
    expect(onToggle).toHaveBeenCalledOnce();
  });
});

describe("TransactionsFilterBar amount range", () => {
  it.each([
    [{ min: 1500, max: null }, "≥ 1500 CZK"],
    [{ min: null, max: 200 }, "≤ 200 CZK"],
    [{ min: 200, max: 1500 }, "200 – 1500 CZK"],
  ])("names the currency of the range %o", (amountRange, label) => {
    renderBar({}, { amountRange });

    expect(screen.getByText(label)).toBeInTheDocument();
  });

  it("names the currency where the range is typed", async () => {
    const user = userEvent.setup();
    renderBar({});

    await user.click(screen.getByRole("button", { name: "Amount" }));

    expect(await screen.findByText("Min (CZK)")).toBeInTheDocument();
    expect(screen.getByText("Max (CZK)")).toBeInTheDocument();
  });
});

describe("TransactionsFilterBar net readouts", () => {
  it("shows neither readout when there is nothing to report", () => {
    renderBar({});

    expect(screen.queryByText("Selected net")).not.toBeInTheDocument();
    expect(screen.queryByText("Filtered net")).not.toBeInTheDocument();
  });

  it("shows the selected net on its own", () => {
    renderBar({ selectedNet: net([{ currency: "USD", amount: -131.5 }]) });

    expect(screen.getByText("Selected net")).toBeInTheDocument();
    // The pill names the currency beside the figure, so the figure itself
    // carries no symbol.
    expect(screen.getByText("USD")).toBeInTheDocument();
    expect(screen.getByText("131.50")).toBeInTheDocument();
    expect(screen.queryByText("Filtered net")).not.toBeInTheDocument();
  });

  it("shows both readouts at once", () => {
    renderBar({
      selectedNet: net([{ currency: "USD", amount: -20 }]),
      filteredNet: net([{ currency: "USD", amount: 500 }]),
    });

    expect(screen.getByText("Selected net")).toBeInTheDocument();
    expect(screen.getByText("Filtered net")).toBeInTheDocument();
    expect(screen.getByText("20.00")).toBeInTheDocument();
    expect(screen.getByText("500.00")).toBeInTheDocument();
  });

  it("lists one figure per currency rather than converting", () => {
    renderBar({
      filteredNet: net([
        { currency: "USD", amount: -60 },
        { currency: "EUR", amount: 60 },
      ]),
    });

    expect(screen.getByText("USD")).toBeInTheDocument();
    expect(screen.getByText("EUR")).toBeInTheDocument();
    expect(screen.getAllByText("60.00")).toHaveLength(2);
  });

  it("leads with the converted figure and keeps the breakdown beside it", () => {
    renderBar({
      filteredNet: net(
        [
          { currency: "USD", amount: -60 },
          { currency: "EUR", amount: -40 },
        ],
        { currency: "USD", amount: -104 },
      ),
    });

    // The converted headline carries its symbol; the pills stay unsymbolled, so
    // the "$" is what distinguishes it from the breakdown.
    expect(screen.getByText("$104.00")).toBeInTheDocument();
    expect(screen.getByText("USD")).toBeInTheDocument();
    expect(screen.getByText("EUR")).toBeInTheDocument();
  });

  it("shows the breakdown alone when conversion was withheld", () => {
    renderBar({
      filteredNet: net([
        { currency: "USD", amount: -60 },
        { currency: "JPY", amount: -400 },
      ]),
    });

    expect(screen.getByText("Filtered net")).toBeInTheDocument();
    expect(screen.getByText("JPY")).toBeInTheDocument();
    // No symbol anywhere means no converted headline was rendered.
    expect(screen.queryByText(/\$/)).not.toBeInTheDocument();
  });

  /** The readouts used to render only on desktop. */
  it("renders the readouts on mobile too", () => {
    renderBar({ filteredNet: net([{ currency: "USD", amount: 500 }]) }, { isMobile: true });

    expect(screen.getByText("Filtered net")).toBeInTheDocument();
    expect(screen.getByText("500.00")).toBeInTheDocument();
  });
});

describe("TransactionsFilterBar cash flow", () => {
  it("shows the cash flow filter only while a link set it", () => {
    renderBar({});
    expect(screen.queryByRole("button", { name: /Cash flow/ })).not.toBeInTheDocument();
    renderBar({}, { selectedFlows: new Set(["income"]) });
    expect(screen.getByRole("button", { name: /Cash flow/ })).toHaveTextContent("Income");
  });
});

describe("TransactionsFilterBar search box", () => {
  it("uses the translated placeholder, as Activities does", () => {
    for (const isMobile of [false, true]) {
      const { unmount } = renderBar({}, { isMobile });
      expect(screen.getByPlaceholderText(enCommon.search_placeholder)).toBeInTheDocument();
      unmount();
    }
  });
});

describe("TransactionsFilterBar for one account", () => {
  it("keeps the desktop bar to search and Status", () => {
    renderBar({}, { singleAccount: true });

    expect(screen.getByPlaceholderText(enCommon.search_placeholder)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Status" })).toBeInTheDocument();
    for (const name of ["Account", "Type", "Category"]) {
      expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
    }
  });

  it("offers every filter but Account in the phone's sheet", async () => {
    const user = userEvent.setup();
    renderBar({}, { isMobile: true, singleAccount: true });

    await user.click(screen.getByRole("button", { name: "Filter transactions" }));

    expect(await screen.findByRole("button", { name: "Status" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Type" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Category" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Account" })).not.toBeInTheDocument();
  });
});

describe("TransactionsFilterBar display options", () => {
  it("offers them in a menu of their own on a phone, not among the filters", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    renderBar(
      {},
      {
        isMobile: true,
        displayOptions: [
          { id: "bankDescription", label: "Bank description", checked: true, onChange },
        ],
      },
    );

    await user.click(screen.getByRole("button", { name: "Display Options" }));
    expect(await screen.findByRole("group", { name: "Display" })).toBeInTheDocument();
    await user.click(screen.getByRole("switch", { name: "Bank description" }));
    expect(onChange).toHaveBeenCalledExactlyOnceWith(false);

    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Filter transactions" }));
    expect(await screen.findByRole("button", { name: "Status" })).toBeInTheDocument();
    expect(screen.queryByRole("switch")).not.toBeInTheDocument();
  });
});
