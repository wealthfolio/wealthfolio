import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ComponentProps } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ACTIVITY_SUBTYPES, ActivityType } from "@/lib/constants";
import type { ActivityDetails, CashBalanceScope } from "@/lib/types";
import { ActivityTable } from "./activity-table";
import { ActivityTableMobile } from "./activity-table-mobile";

vi.mock("@/pages/activity/hooks/use-activity-mutations", () => ({
  useActivityMutations: () => ({ duplicateActivityMutation: { mutateAsync: vi.fn() } }),
}));

vi.mock("@/hooks/use-balance-privacy", () => ({
  useBalancePrivacy: () => ({ isBalanceHidden: false }),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({
    settings: { baseCurrency: "USD", timezone: "America/New_York" },
  }),
}));

vi.mock("@/hooks/use-platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/hooks/use-platform")>()),
  usePlatform: () => ({ isIOS: false, isMobile: false }),
}));

// Avatars and the row menu's sheets load through the platform adapter, which
// jsdom lacks; neither is under test here.
vi.mock("@/components/ticker-avatar", () => ({ TickerAvatar: () => null }));
vi.mock("../activity-operations", () => ({ ActivityOperations: () => null }));

vi.mock("react-router-dom", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-router-dom")>()),
  useNavigate: () => vi.fn(),
}));

// Lay out every row: jsdom has no sizes for the virtualizer to measure.
vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({ count }: { count: number }) => {
    const items = Array.from({ length: count }, (_, index) => ({
      index,
      key: index,
      start: index * 60,
      size: 60,
      end: (index + 1) * 60,
      lane: 0,
    }));
    return {
      getVirtualItems: () => items,
      measurementsCache: items,
      getTotalSize: () => count * 60,
      measureElement: () => undefined,
      options: { scrollMargin: 0 },
    };
  },
  observeElementOffset: vi.fn(),
}));

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function row(
  id: string,
  balance: string | null,
  scope: CashBalanceScope | null,
  date = "2026-04-02T15:00:00Z",
): ActivityDetails {
  return {
    id,
    activityType: ActivityType.DEPOSIT,
    date,
    quantity: null,
    unitPrice: null,
    amount: "100",
    fee: "0",
    currency: "USD",
    needsReview: false,
    createdAt: date,
    updatedAt: date,
    assetId: "",
    assetSymbol: "",
    accountId: "account-1",
    accountName: "Checking",
    accountCurrency: "USD",
    cashBalance: balance,
    cashBalanceCurrency: balance == null ? null : "USD",
    cashBalanceScope: scope,
  };
}

function renderTable(
  activities: ActivityDetails[],
  { groupByDay = false, hasNextPage = false } = {},
) {
  return render(
    <ActivityTable
      activities={activities}
      isLoading={false}
      sorting={[{ id: "date", desc: true }]}
      onSortingChange={vi.fn()}
      groupByDay={groupByDay}
      hasNextPage={hasNextPage}
      handleEdit={vi.fn()}
      handleDelete={vi.fn()}
    />,
    // Rows with an asset link to its page.
    { wrapper: MemoryRouter },
  );
}

function renderCards(
  activities: ActivityDetails[],
  isCompactView: boolean,
  { groupByDay = false } = {},
) {
  return render(
    <ActivityTableMobile
      activities={activities}
      isCompactView={isCompactView}
      groupByDay={groupByDay}
      handleEdit={vi.fn()}
      handleDelete={vi.fn()}
      onDuplicate={vi.fn()}
    />,
    { wrapper: MemoryRouter },
  );
}

/** A purchase, so that the only "Cash" on screen is the day header's. */
function trade(id: string, balance: string, date: string): ActivityDetails {
  return {
    ...row(id, balance, "DAY", date),
    activityType: ActivityType.BUY,
    assetId: "AAPL",
    assetSymbol: "AAPL",
    quantity: "1",
    unitPrice: "100",
  };
}

/**
 * Days as the app's timezone (New York) sees them, not as UTC does: the first
 * two rows fall on different UTC dates but the same local day, and the last
 * two share a UTC date but not a local day.
 */
const daysAcrossUtcMidnight = () => [
  trade("late", "15480.19", "2026-10-15T03:30:00Z"),
  trade("early", "15480.19", "2026-10-14T17:25:00Z"),
  trade("previous-evening", "14973.29", "2026-10-14T03:00:00Z"),
];

/** Two days of a brokerage in date order, newest first, with end-of-day cash. */
const brokerageDays = () => [
  trade("buy", "15480.19", "2026-10-14T17:25:00Z"),
  trade("sell", "15480.19", "2026-10-14T17:20:00Z"),
  trade("withdrawal", "14973.29", "2026-10-09T16:00:00Z"),
];

describe("activity lists' cash balances", () => {
  it("leaves end-of-day balances out of a table without day headers", () => {
    renderTable([row("dividend", "3501.35", "DAY"), row("buy", "3501.35", "DAY")]);

    expect(screen.queryByRole("columnheader", { name: /balance/i })).toBeNull();
    expect(screen.queryByText("$3,501.35")).toBeNull();
  });

  it("shows the balance after each row, scoped or not, and no end-of-day value beside them", () => {
    renderTable([
      row("rent", "954.90", "ROW"),
      row("older-client", "1000.00", null),
      row("day-end", "3501.35", "DAY"),
    ]);

    expect(screen.getByRole("columnheader", { name: /balance/i })).toBeInTheDocument();
    expect(screen.getByText("$954.90")).toBeInTheDocument();
    expect(screen.getByText("$1,000.00")).toBeInTheDocument();
    expect(screen.queryByText("$3,501.35")).toBeNull();
  });

  it.each([true, false])("shows only after-row balances on cards (compact: %s)", (compact) => {
    renderCards([row("rent", "954.90", "ROW"), row("day-end", "3501.35", "DAY")], compact);

    expect(screen.getByText("$954.90")).toBeInTheDocument();
    expect(screen.queryByText("$3,501.35")).toBeNull();
  });
});

const headerNames = () =>
  screen
    .getAllByRole("columnheader")
    .map((header) => header.textContent)
    .filter(Boolean);

describe("activity table columns", () => {
  const openPanel = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Columns" }));
    return screen.findByRole("dialog", { name: "Columns" });
  };
  const defaults = [
    "Symbol",
    "Date",
    "Type",
    "Quantity",
    "Price/Amount",
    "Fee",
    "Tax",
    "Total",
    "Account",
  ];

  it("moves columns behind Symbol, remembers the order and resets it", async () => {
    const { unmount } = renderTable(brokerageDays());
    expect(headerNames()).toEqual(defaults);

    let panel = await openPanel();
    expect(within(panel).queryByRole("checkbox", { name: "Symbol" })).toBeNull();
    // Date and Type can move, but always show.
    expect(within(panel).getByRole("checkbox", { name: "Type" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    fireEvent.click(within(panel).getByRole("button", { name: "Move Type up" }));
    // The panel stays open for the next move.
    fireEvent.click(within(panel).getByRole("button", { name: "Move Account up" }));
    const moved = [
      "Symbol",
      "Type",
      "Date",
      "Quantity",
      "Price/Amount",
      "Fee",
      "Tax",
      "Account",
      "Total",
    ];
    expect(headerNames()).toEqual(moved);

    unmount();
    renderTable(brokerageDays());
    expect(headerNames()).toEqual(moved);

    panel = await openPanel();
    fireEvent.click(within(panel).getByRole("button", { name: "Reset column order" }));
    expect(headerNames()).toEqual(defaults);
  });

  it("ends a day's cash under Total where Total was moved to", () => {
    localStorage.setItem(
      "activity-table-column-order",
      JSON.stringify(["assetSymbol", "date", "activityType", "quantity", "value"]),
    );
    renderTable(brokerageDays(), { groupByDay: true });

    const [, firstDay] = screen.getAllByRole("row");
    const cells = within(firstDay).getAllByRole<HTMLTableCellElement>("cell");
    expect(cells[1]).toHaveTextContent("$15,480.19");
    expect(cells[0].colSpan + cells[1].colSpan - 1).toBe(headerNames().indexOf("Total"));
  });

  it("puts a day's cash at the end of the row when Total is too far forward to fit it", () => {
    localStorage.setItem(
      "activity-table-column-order",
      JSON.stringify(["assetSymbol", "date", "value", "activityType"]),
    );
    renderTable(brokerageDays(), { groupByDay: true });

    const [, firstDay] = screen.getAllByRole("row");
    const cells = within(firstDay).getAllByRole("cell");
    expect(cells).toHaveLength(1);
    expect(cells[0]).toHaveTextContent("$15,480.19");
  });
});

describe("day-grouped activity table", () => {
  it("heads each day with its date, count and end-of-day cash", () => {
    renderTable(brokerageDays(), { groupByDay: true });

    const [, firstDay, , , secondDay] = screen.getAllByRole("row");
    expect(within(firstDay).getByText("Wednesday, Oct 14, 2026")).toBeInTheDocument();
    expect(within(firstDay).getByText("2 activities")).toBeInTheDocument();
    expect(within(firstDay).getByText("Cash")).toBeInTheDocument();
    expect(within(firstDay).getByText("$15,480.19")).toBeInTheDocument();
    expect(within(secondDay).getByText("Friday, Oct 9, 2026")).toBeInTheDocument();
    expect(within(secondDay).getByText("$14,973.29")).toBeInTheDocument();
    // A single row needs no count.
    expect(within(secondDay).queryByText(/activit/)).toBeNull();
    // Each day's cash appears once, in its header, never as a column.
    expect(screen.getAllByText("$15,480.19")).toHaveLength(1);
    expect(screen.queryByRole("columnheader", { name: /balance/i })).toBeNull();
  });

  it("gives each row its time, leaving the date to the header", () => {
    renderTable(brokerageDays(), { groupByDay: true });

    expect(screen.getByText("1:25 PM")).toBeInTheDocument();
    expect(screen.getByText("12:00 PM")).toBeInTheDocument();
    expect(screen.queryByText("Oct 14, 2026")).toBeNull();
  });

  it("leaves the count off the last day while more pages are pending", () => {
    renderTable([...brokerageDays(), trade("deposit", "15473.29", "2026-10-09T13:00:00Z")], {
      groupByDay: true,
      hasNextPage: true,
    });

    expect(screen.getByText("2 activities")).toBeInTheDocument();
    expect(screen.getAllByText(/activities/)).toHaveLength(1);
    // The day's cash does not depend on how many of its rows are loaded.
    expect(screen.getByText("$14,973.29")).toBeInTheDocument();
  });

  it("groups rows by the day the app's timezone shows, not the UTC date", () => {
    renderTable(daysAcrossUtcMidnight(), { groupByDay: true });

    const [, firstDay, late, early, secondDay, previousEvening] = screen.getAllByRole("row");
    expect(within(firstDay).getByText("Wednesday, Oct 14, 2026")).toBeInTheDocument();
    expect(within(firstDay).getByText("2 activities")).toBeInTheDocument();
    expect(within(firstDay).getByText("$15,480.19")).toBeInTheDocument();
    expect(within(late).getByText("11:30 PM")).toBeInTheDocument();
    expect(within(early).getByText("1:25 PM")).toBeInTheDocument();
    expect(within(secondDay).getByText("Tuesday, Oct 13, 2026")).toBeInTheDocument();
    expect(within(secondDay).getByText("$14,973.29")).toBeInTheDocument();
    expect(within(previousEvening).getByText("11:00 PM")).toBeInTheDocument();
    expect(screen.getAllByRole("row")).toHaveLength(6);
  });

  it("shows no cash in the header of a day without an end-of-day balance", () => {
    renderTable(
      [
        row("rent", "954.90", "ROW", "2026-10-14T17:25:00Z"),
        row("payroll", "2604.90", "ROW", "2026-10-14T12:00:00Z"),
      ],
      { groupByDay: true },
    );

    const [, header] = screen.getAllByRole("row");
    expect(within(header).getByText("Wednesday, Oct 14, 2026")).toBeInTheDocument();
    expect(within(header).queryByText("Cash")).toBeNull();
    // A cash account keeps the balance after each row.
    expect(screen.getByRole("columnheader", { name: /balance/i })).toBeInTheDocument();
    expect(screen.getByText("$954.90")).toBeInTheDocument();
    expect(screen.getByText("$2,604.90")).toBeInTheDocument();
  });
});

describe("day-grouped activity cards", () => {
  // A day is named without its year only while it is recent.
  beforeEach(() => void vi.useFakeTimers({ now: new Date("2026-10-20T12:00:00Z") }));
  afterEach(() => void vi.useRealTimers());

  it("groups cards by the day the app's timezone shows, not the UTC date", () => {
    renderCards(daysAcrossUtcMidnight(), true, { groupByDay: true });

    expect(screen.getByText("Wed, Oct 14")).toBeInTheDocument();
    expect(screen.getByText("Tue, Oct 13")).toBeInTheDocument();
    expect(screen.queryByText("Thu, Oct 15")).toBeNull();
    expect(screen.getAllByText("Cash")).toHaveLength(2);
    expect(screen.getAllByText("$15,480.19")).toHaveLength(1);
    expect(screen.getAllByText("$14,973.29")).toHaveLength(1);
  });

  it("heads each day's cards with its date and end-of-day cash", () => {
    renderCards(brokerageDays(), true, { groupByDay: true });

    expect(screen.getByText("Wed, Oct 14")).toBeInTheDocument();
    expect(screen.getAllByText("Cash")).toHaveLength(2);
    expect(screen.getAllByText("$15,480.19")).toHaveLength(1);
    expect(screen.queryByText(/Oct 14, 2026/)).toBeNull();
  });

  it("gives detailed cards the time alone under a day heading", () => {
    renderCards(brokerageDays(), false, { groupByDay: true });

    expect(screen.getByText("1:25 PM")).toBeInTheDocument();
    expect(screen.queryByText("Oct 14, 2026")).toBeNull();
    expect(screen.queryByText("1:25:00 PM")).toBeNull();
  });

  it("keeps the date on cards without day headings", () => {
    renderCards(brokerageDays(), true);

    expect(screen.getAllByText(/^Oct 14, 2026 · Buy/)).toHaveLength(2);
    expect(screen.queryByText("Wed, Oct 14")).toBeNull();
  });
});

describe("a phone row", () => {
  it("leaves out a quantity of zero", () => {
    renderCards([income(ActivityType.DIVIDEND, { subtype: ACTIVITY_SUBTYPES.DRIP })], true);

    expect(screen.queryByText(/shares/)).toBeNull();
  });

  it("opens the activity when tapped", () => {
    const handleEdit = vi.fn();
    const activity = trade("buy", "15480.19", "2026-10-14T17:25:00Z");
    render(
      <ActivityTableMobile
        activities={[activity]}
        isCompactView
        handleEdit={handleEdit}
        handleDelete={vi.fn()}
        onDuplicate={vi.fn()}
      />,
      { wrapper: MemoryRouter },
    );
    fireEvent.click(screen.getByText("AAPL"));
    expect(handleEdit).toHaveBeenCalledExactlyOnceWith(activity);
  });
});

/** Income worth 85: a cash dividend names its paying asset like any other. */
function income(
  activityType: ActivityDetails["activityType"],
  fields: Partial<ActivityDetails> = {},
): ActivityDetails {
  return {
    ...row(`${activityType}-${fields.subtype ?? "cash"}`, null, null),
    activityType,
    assetId: "TESTCO",
    assetSymbol: "TESTCO",
    quantity: "0",
    unitPrice: "0",
    amount: "85",
    ...fields,
  };
}

const cashIncome = () => [
  income(ActivityType.DIVIDEND),
  income(ActivityType.INTEREST, { assetId: "SOL", assetSymbol: "SOL" }),
];

/** Income received as units, valued at 42.50 each. */
const incomeInKind = () => [
  income(ActivityType.DIVIDEND, {
    subtype: ACTIVITY_SUBTYPES.DRIP,
    quantity: "2",
    unitPrice: "42.5",
  }),
  income(ActivityType.DIVIDEND, {
    subtype: ACTIVITY_SUBTYPES.DIVIDEND_IN_KIND,
    quantity: "2",
    unitPrice: "42.5",
  }),
  income(ActivityType.INTEREST, {
    subtype: ACTIVITY_SUBTYPES.STAKING_REWARD,
    assetId: "SOL",
    assetSymbol: "SOL",
    quantity: "2",
    unitPrice: "42.5",
  }),
];

function priceAmountCell() {
  const header = screen.getByRole("columnheader", { name: /price\/amount/i });
  const column = screen.getAllByRole("columnheader").indexOf(header);
  const [, activityRow] = screen.getAllByRole("row");
  return within(activityRow).getAllByRole("cell")[column];
}

describe("income in the Price/Amount slot", () => {
  it.each(cashIncome())("shows the amount of a cash $activityType with a symbol", (activity) => {
    renderTable([activity]);

    expect(priceAmountCell()).toHaveTextContent("$85.00");
  });

  it.each(incomeInKind())("shows the unit price of a $subtype", (activity) => {
    renderTable([activity]);

    expect(priceAmountCell()).toHaveTextContent("$42.50");
  });

  it.each(cashIncome())("gives a detailed card the amount of a cash $activityType", (activity) => {
    renderCards([activity], false);

    expect(screen.queryByText("Price")).toBeNull();
    expect(screen.getByText("Amount").parentElement).toHaveTextContent("$85.00");
  });

  it.each(incomeInKind())("gives a detailed card the unit price of a $subtype", (activity) => {
    renderCards([activity], false);

    expect(screen.getByText("Price").parentElement).toHaveTextContent("$42.50");
  });
});

describe("what a phone row shows beside the activity", () => {
  const roth = {
    ...trade("buy", "15480.19", "2026-10-14T17:25:00Z"),
    accountId: "roth",
    accountName: "Roth IRA",
    quantity: "10",
    unitPrice: "22.75",
  };
  const joint = { ...roth, id: "buy-2", accountId: "joint", accountName: "Joint Brokerage" };
  const show = (
    activities: ActivityDetails[],
    display?: ComponentProps<typeof ActivityTableMobile>["display"],
  ) =>
    render(
      <ActivityTableMobile
        activities={activities}
        isCompactView
        display={display}
        groupByDay
        handleEdit={vi.fn()}
        handleDelete={vi.fn()}
        onDuplicate={vi.fn()}
      />,
      { wrapper: MemoryRouter },
    );

  it("names each row's account when the list covers several", () => {
    show([roth, joint]);
    expect(screen.getByText("Buy · 10 shares · Roth IRA")).toBeInTheDocument();
    expect(screen.getByText("Buy · 10 shares · Joint Brokerage")).toBeInTheDocument();
  });

  it("leaves the account out of a single account's list", () => {
    show([roth, { ...roth, id: "buy-2" }]);
    expect(screen.getAllByText("Buy · 10 shares")).toHaveLength(2);
  });

  it("shows the price and hides the account when asked", () => {
    show([roth, joint], { account: false, price: true });
    expect(screen.getAllByText("Buy · 10 shares @ $22.75")).toHaveLength(2);
  });

  it("shows no price on a cash dividend", () => {
    show([{ ...income(ActivityType.DIVIDEND), unitPrice: "85", quantity: "1" }], {
      account: true,
      price: true,
    });
    expect(screen.getByText("Dividend · 1 share")).toBeInTheDocument();
  });
});

describe("the colour of an activity's value", () => {
  const interest = income(ActivityType.INTEREST, { accountId: "a", unitPrice: "0" });
  const buy = { ...trade("buy", "15480.19", "2026-10-14T17:25:00Z"), accountId: "a", amount: "85" };

  it.each([
    ["dividend", income(ActivityType.DIVIDEND), "CASH", true],
    ["purchase", buy, "SECURITIES", false],
    ["card's interest charge", interest, "CREDIT_CARD", false],
  ])("tells whether a %s is income, in both layouts", (_name, activity, accountType, isIncome) => {
    const shared = {
      activities: [activity as ActivityDetails],
      accountTypeById: new Map([[(activity as ActivityDetails).accountId, accountType]]),
      handleEdit: vi.fn(),
      handleDelete: vi.fn(),
      onDuplicate: vi.fn(),
    };
    const phone = render(<ActivityTableMobile {...shared} isCompactView />, {
      wrapper: MemoryRouter,
    });
    expect(phone.container.querySelectorAll(".text-success")).toHaveLength(isIncome ? 1 : 0);
    phone.unmount();

    const table = render(
      <ActivityTable {...shared} isLoading={false} sorting={[]} onSortingChange={vi.fn()} />,
      { wrapper: MemoryRouter },
    );
    const values = [...table.container.querySelectorAll("td .text-success")];
    expect(values.some((value) => value.textContent === "+$85.00")).toBe(isIncome);
  });
});

describe("an empty activity list", () => {
  const actions = { onAdd: vi.fn(), onImport: vi.fn() };

  it("offers to import a file beside adding an activity", () => {
    render(
      <ActivityTable
        activities={[]}
        isLoading={false}
        sorting={[]}
        onSortingChange={vi.fn()}
        handleEdit={vi.fn()}
        handleDelete={vi.fn()}
        {...actions}
      />,
      { wrapper: MemoryRouter },
    );

    expect(screen.getByRole("button", { name: "Add Transaction" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Import from file" }));
    expect(actions.onImport).toHaveBeenCalledOnce();
  });

  it("offers the same on a phone", () => {
    render(
      <ActivityTableMobile
        activities={[]}
        isCompactView={true}
        handleEdit={vi.fn()}
        handleDelete={vi.fn()}
        onDuplicate={vi.fn()}
        {...actions}
      />,
      { wrapper: MemoryRouter },
    );

    expect(screen.getByRole("button", { name: "Import from file" })).toBeInTheDocument();
  });

  it("offers only to clear filters when filters hide every activity", () => {
    render(
      <ActivityTable
        activities={[]}
        isLoading={false}
        sorting={[]}
        onSortingChange={vi.fn()}
        handleEdit={vi.fn()}
        handleDelete={vi.fn()}
        filtersActive
        onClearFilters={vi.fn()}
        {...actions}
      />,
      { wrapper: MemoryRouter },
    );

    expect(screen.queryByRole("button", { name: "Import from file" })).toBeNull();
  });
});
