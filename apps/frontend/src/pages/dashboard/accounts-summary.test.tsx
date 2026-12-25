import { calculatePerformanceSummaries } from "@/adapters";
import { useAccounts } from "@/hooks/use-accounts";
import { useCurrentAccountValuations } from "@/hooks/use-current-account-valuations";
import { useSettingsContext } from "@/lib/settings-provider";
import type {
  Account,
  AccountValuation,
  CurrentAccountValuation,
  PerformanceResult,
  PerformanceSummaryMap,
  PerformanceSummaryScope,
  Settings,
  TrackingMode,
} from "@/lib/types";
import { AccountType } from "@/lib/types";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { AccountsSummary } from "./accounts-summary";

vi.mock("@/adapters", () => ({
  calculatePerformanceSummaries: vi.fn(),
  performanceSummaryScopeKey: (accountIds: string[], reportingCurrency?: "account") =>
    `accounts:${[...new Set(accountIds)].sort().join(",")}${reportingCurrency ? "|account" : ""}`,
}));

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: vi.fn(),
}));

vi.mock("@/hooks/use-current-account-valuations", () => ({
  useCurrentAccountValuations: vi.fn(),
}));

const mockInstitutionNames = vi.hoisted(() => new Map<string, string>());
const mockBrokerLogos = vi.hoisted(() => new Map<string, string>());
vi.mock("@/hooks/use-institutions", () => ({
  useInstitutionNames: () => ({ names: mockInstitutionNames, isLoading: false }),
  useBrokerLogos: ({ enabled }: { enabled: boolean }) => (enabled ? mockBrokerLogos : new Map()),
}));

vi.mock("@/hooks/use-name-comparator", () => ({
  useNameComparator: () => (a: string, b: string) => a.localeCompare(b),
}));

// The dialog has its own test.
vi.mock("./account-order-dialog", () => ({
  AccountOrderDialog: ({
    accounts,
    onSave,
  }: {
    accounts: Account[];
    onSave: (ids: string[]) => Promise<void>;
  }) => (
    <button onClick={() => void onSave(accounts.map(({ id }) => id).reverse())}>
      {`reorder:${accounts.map(({ name }) => name).join(",")}`}
    </button>
  ),
  OrderDialog: ({
    items,
    onSave,
  }: {
    items: { id: string; name: string; icon: React.ReactNode }[];
    onSave: (ids: string[]) => Promise<void>;
  }) => (
    <button onClick={() => void onSave(items.map(({ id }) => id).reverse())}>
      {`reorder-groups:${items.map(({ name }) => name).join(",")}`}
      {items.map(({ id, icon }) => (
        <span key={id}>{icon}</span>
      ))}
    </button>
  ),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: vi.fn(),
}));

vi.mock("@tanstack/react-query", () => ({
  keepPreviousData: Symbol("keepPreviousData"),
  useQuery: vi.fn(),
  useQueryClient: vi.fn(),
}));

vi.mock("@wealthfolio/ui", () => ({
  usePersistentState: (key: string, initial: unknown) => {
    const [value, setValue] = useState(() => JSON.parse(localStorage.getItem(key) ?? "null"));
    return [
      value ?? initial,
      (next: unknown) => {
        localStorage.setItem(key, JSON.stringify(next));
        setValue(next);
      },
    ];
  },
  PrivacyAmount: ({ value, currency }: { value: number; currency: string }) => (
    <span>{`value:${currency}:${value}`}</span>
  ),
  GainAmount: ({
    value,
    currency,
    showSign = true,
  }: {
    value: number;
    currency: string;
    showSign?: boolean;
  }) => <span>{`gain-amount:${currency}:${showSign}:${value}`}</span>,
  GainPercent: ({ value }: { value: number }) => <span>{`gain-percent:${value}`}</span>,
}));

vi.mock("@wealthfolio/ui/components/ui/button", () => ({
  Button: ({
    children,
    ...props
  }: React.ButtonHTMLAttributes<HTMLButtonElement> & { children: React.ReactNode }) => (
    <button {...props}>{children}</button>
  ),
}));

vi.mock("@wealthfolio/ui/components/ui/icons", () => ({
  Icons: {
    ChevronDown: () => <span>chevron-down</span>,
    ChevronRight: () => <span>chevron-right</span>,
    ListFilter: () => <span>list-filter</span>,
    WalletCards: () => <span>group-icon</span>,
    Banknote: () => <span>dollar</span>,
    CreditCard: () => <span>credit-card</span>,
    Bitcoin: () => <span>bitcoin</span>,
    Wallet: () => <span>wallet</span>,
    AlertTriangle: () => <span>alert-triangle</span>,
  },
}));

vi.mock("@wealthfolio/ui/components/ui/popover", () => ({
  Popover: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  PopoverTrigger: () => null,
  PopoverContent: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));

vi.mock("@/components/institution-logo", () => ({
  InstitutionLogo: ({ institution }: { institution: { id: string; logoUrl?: string } }) => (
    <span>{`logo:${institution.id}${institution.logoUrl ? `:${institution.logoUrl}` : ""}`}</span>
  ),
}));

vi.mock("@wealthfolio/ui/components/ui/separator", () => ({
  Separator: () => <span>|</span>,
}));

vi.mock("@wealthfolio/ui/components/ui/skeleton", () => ({
  Skeleton: () => <div>loading</div>,
}));

vi.mock("@wealthfolio/ui/components/ui/tooltip", () => ({
  Tooltip: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  TooltipTrigger: ({ children }: { children: React.ReactNode }) => <>{children}</>,
  TooltipContent: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));

const mockCalculatePerformanceSummaries = vi.mocked(calculatePerformanceSummaries);
const mockUseAccounts = vi.mocked(useAccounts);
const mockUseCurrentAccountValuations = vi.mocked(useCurrentAccountValuations);
const mockUseSettingsContext = vi.mocked(useSettingsContext);
const mockUseQuery = vi.mocked(useQuery);
const mockUpdateSettings = vi.fn().mockResolvedValue(undefined);

const mockSettings: Settings = {
  theme: "light",
  font: "font-sans",
  language: "en",
  formattingRegion: "US",
  baseCurrency: "USD",
  defaultReturnMetric: "twr",
  timezone: "America/Chicago",
  onboardingCompleted: true,
  autoUpdateCheckEnabled: true,
  menuBarVisible: true,
  syncEnabled: false,
};

function createAccount(overrides: Partial<Account>): Account {
  const accountType = overrides.accountType ?? AccountType.SECURITIES;
  const trackingMode = overrides.trackingMode ?? ("TRANSACTIONS" as TrackingMode);

  return {
    id: overrides.id ?? "account-1",
    name: overrides.name ?? "Account 1",
    accountType,
    group: overrides.group,
    currency: overrides.currency ?? "USD",
    isDefault: overrides.isDefault ?? false,
    isActive: overrides.isActive ?? true,
    isArchived: overrides.isArchived ?? false,
    trackingMode,
    createdAt: overrides.createdAt ?? new Date("2026-01-01T00:00:00Z"),
    updatedAt: overrides.updatedAt ?? new Date("2026-01-01T00:00:00Z"),
    platformId: overrides.platformId,
    accountNumber: overrides.accountNumber,
    meta: overrides.meta,
    provider: overrides.provider,
    providerAccountId: overrides.providerAccountId,
  };
}

function createValuation(overrides: Partial<AccountValuation>): AccountValuation {
  return {
    id: overrides.id ?? `valuation-${overrides.accountId ?? "account-1"}`,
    accountId: overrides.accountId ?? "account-1",
    valuationDate: overrides.valuationDate ?? "2026-03-17",
    accountCurrency: overrides.accountCurrency ?? "USD",
    baseCurrency: overrides.baseCurrency ?? "USD",
    fxRateToBase: overrides.fxRateToBase ?? 1,
    cashBalance: overrides.cashBalance ?? 0,
    investmentMarketValue: overrides.investmentMarketValue ?? 0,
    totalValue: overrides.totalValue ?? 0,
    costBasis: overrides.costBasis ?? 0,
    bookBasis: overrides.bookBasis ?? overrides.costBasis ?? overrides.cashBalance ?? 0,
    netContribution: overrides.netContribution ?? 0,
    cashBalanceBase: overrides.cashBalanceBase ?? overrides.cashBalance ?? 0,
    investmentMarketValueBase:
      overrides.investmentMarketValueBase ?? overrides.investmentMarketValue ?? 0,
    totalValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 0,
    costBasisBase: overrides.costBasisBase ?? overrides.costBasis ?? 0,
    bookBasisBase: overrides.bookBasisBase ?? overrides.bookBasis ?? overrides.costBasis ?? 0,
    netContributionBase: overrides.netContributionBase ?? overrides.netContribution ?? 0,
    externalInflowBase: overrides.externalInflowBase ?? 0,
    externalOutflowBase: overrides.externalOutflowBase ?? 0,
    externalFlowSource: overrides.externalFlowSource ?? "UNKNOWN",
    performanceEligibleValueBase:
      overrides.performanceEligibleValueBase ?? overrides.totalValue ?? 0,
    valueStatus: overrides.valueStatus ?? "complete",
    basisStatus: overrides.basisStatus ?? "notApplicable",
    calculatedAt: overrides.calculatedAt ?? "2026-03-17T00:00:00Z",
  };
}

function createCurrentValuation(
  overrides: Partial<CurrentAccountValuation>,
): CurrentAccountValuation {
  return {
    accountId: overrides.accountId ?? "account-1",
    accountCurrency: overrides.accountCurrency ?? "USD",
    baseCurrency: overrides.baseCurrency ?? "USD",
    fxRateToBase: overrides.fxRateToBase === undefined ? 1 : overrides.fxRateToBase,
    cashBalance: overrides.cashBalance ?? 0,
    investmentMarketValue: overrides.investmentMarketValue ?? 0,
    totalValue: overrides.totalValue ?? 0,
    cashBalanceBase: overrides.cashBalanceBase ?? overrides.cashBalance ?? 0,
    investmentMarketValueBase:
      overrides.investmentMarketValueBase ?? overrides.investmentMarketValue ?? 0,
    totalValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 0,
    sourceDataAsOf: overrides.sourceDataAsOf ?? "2026-03-17T11:59:00Z",
    calculatedAt: overrides.calculatedAt ?? "2026-03-17T12:00:00Z",
    warnings: overrides.warnings ?? [],
    valueStatus: overrides.valueStatus ?? "complete",
    accountValueStatus: overrides.accountValueStatus ?? "complete",
  };
}

interface PerformanceFixture {
  pnl: number | null;
  returnValue: number | null;
  dataQuality?: PerformanceResult["dataQuality"];
  returns?: PerformanceResult["returns"];
}

function createPerformanceResult(
  overrides: Partial<PerformanceResult> & Partial<PerformanceFixture> = {},
): PerformanceResult {
  const returnValue = overrides.returnValue ?? null;
  const pnl = overrides.pnl ?? null;

  return {
    scope: overrides.scope ?? { id: "performance-1", currency: "USD" },
    period: overrides.period ?? { startDate: null, endDate: null },
    returns: overrides.returns ?? {
      twr:
        returnValue == null ? { unavailableReason: "TWR unavailable." } : { period: returnValue },
      moneyWeighted: { unavailableReason: "MWR unavailable." },
      returnOnCost: { unavailableReason: "Return on cost unavailable." },
    },
    attribution: overrides.attribution ?? {
      contributions: 0,
      distributions: 0,
      income: 0,
      realizedPnl: 0,
      unrealizedPnlChange: pnl ?? 0,
      fxEffect: 0,
      fees: 0,
      taxes: 0,
      residual: 0,
    },
    risk: overrides.risk ?? {
      volatility: null,
      maxDrawdown: null,
      peakDate: null,
      troughDate: null,
      recoveryDate: null,
      drawdownDurationDays: null,
    },
    dataQuality: overrides.dataQuality ?? {
      status: "ok",
      warnings: [],
      notApplicableReasons: [],
    },
    summary: overrides.summary ?? {
      amount: pnl,
      basis: overrides.isMixedTrackingMode ? "mixed" : "marketValue",
      quality: overrides.dataQuality?.status ?? "ok",
      amountStatus: pnl == null ? "unavailable" : "complete",
      basisStatus: overrides.basisStatus ?? "notApplicable",
      reasons: [
        ...(overrides.dataQuality?.warnings ?? []),
        ...(overrides.dataQuality?.notApplicableReasons ?? []),
      ],
    },
    basisStatus: overrides.basisStatus,
    isHoldingsMode: overrides.isHoldingsMode,
    isMixedTrackingMode: overrides.isMixedTrackingMode,
  };
}

function renderAccountsSummary({
  accountIds,
  accounts,
  valuations,
  currentValuations,
  performanceByAccountId = {},
  performanceByScopeKey = {},
  isPerformanceLoading = false,
  accountOrder,
  accountGroupOrder,
}: {
  accountOrder?: string[];
  accountGroupOrder?: string[];
  accountIds?: string[];
  accounts: Account[];
  valuations: AccountValuation[];
  currentValuations?: CurrentAccountValuation[];
  performanceByAccountId?: Record<string, PerformanceFixture>;
  performanceByScopeKey?: Record<string, PerformanceFixture>;
  isPerformanceLoading?: boolean;
}) {
  mockUseSettingsContext.mockReturnValue({
    settings: { ...mockSettings, accountOrder, accountGroupOrder },
    isLoading: false,
    isError: false,
    updateBaseCurrency: vi.fn(),
    updateSettings: mockUpdateSettings,
    refetch: vi.fn(),
  } as unknown as ReturnType<typeof useSettingsContext>);

  mockUseAccounts.mockReturnValue({
    accounts,
    isLoading: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  });

  const defaultCurrentValuations = valuations.map((valuation) =>
    createCurrentValuation({
      accountId: valuation.accountId,
      accountCurrency: valuation.accountCurrency,
      baseCurrency: valuation.baseCurrency,
      fxRateToBase: valuation.fxRateToBase,
      cashBalance: valuation.cashBalance,
      investmentMarketValue: valuation.investmentMarketValue,
      totalValue: valuation.totalValue,
      cashBalanceBase: valuation.cashBalanceBase,
      investmentMarketValueBase: valuation.investmentMarketValueBase,
      totalValueBase: valuation.totalValueBase,
      calculatedAt: valuation.calculatedAt,
    }),
  );

  mockUseCurrentAccountValuations.mockReturnValue({
    currentAccountValuations: currentValuations ?? defaultCurrentValuations,
    isLoading: false,
    isFetching: false,
    error: null,
  });

  const performanceSummaries: Record<string, PerformanceResult> = {};
  for (const account of accounts) {
    const performance = performanceByAccountId[account.id] ?? {
      pnl: null,
      returnValue: null,
    };
    // A foreign account's own scope reports in its own currency.
    const ownCurrency = account.currency !== mockSettings.baseCurrency;
    const key = `accounts:${account.id}${ownCurrency ? "|account" : ""}`;
    performanceSummaries[key] = createPerformanceResult({
      scope: { id: key, currency: ownCurrency ? account.currency : mockSettings.baseCurrency },
      pnl: performance.pnl,
      returnValue: performance.returnValue,
      dataQuality: performance.dataQuality,
      returns: performance.returns,
    });
  }

  const groups = new Map<string, Account[]>();
  for (const account of accounts) {
    const groupName = account.group ?? "Uncategorized";
    if (groupName === "Uncategorized") continue;
    groups.set(groupName, [...(groups.get(groupName) ?? []), account]);
  }
  for (const groupAccounts of groups.values()) {
    if (groupAccounts.length < 2) continue;
    const ids = groupAccounts.map((account) => account.id);
    const key = `accounts:${[...ids].sort().join(",")}`;
    const explicitGroupPerformance = performanceByScopeKey[key];
    const gain = ids.reduce((sum, id) => sum + (performanceByAccountId[id]?.pnl ?? 0), 0);
    const firstReturn = ids
      .map((id) => performanceByAccountId[id]?.returnValue)
      .find((value): value is number => value !== null && value !== undefined);
    performanceSummaries[key] = createPerformanceResult({
      scope: { id: key, currency: "USD" },
      pnl: explicitGroupPerformance?.pnl ?? gain,
      returnValue: explicitGroupPerformance?.returnValue ?? firstReturn ?? null,
      dataQuality: explicitGroupPerformance?.dataQuality,
    });
  }

  mockUseQuery.mockReturnValue({
    isLoading: isPerformanceLoading,
    data: performanceSummaries,
  } as unknown as ReturnType<typeof useQuery>);

  mockCalculatePerformanceSummaries.mockResolvedValue(performanceSummaries);

  return render(
    <MemoryRouter>
      <AccountsSummary accountIds={accountIds} />
    </MemoryRouter>,
  );
}

function getLastPerformanceScopes(): PerformanceSummaryScope[] {
  const lastCall = mockUseQuery.mock.calls[mockUseQuery.mock.calls.length - 1];
  const options = lastCall?.[0] as { queryKey?: unknown[] } | undefined;
  return (options?.queryKey?.[2] ?? []) as PerformanceSummaryScope[];
}

function getLastPerformanceQueryPlaceholderData(): unknown {
  const lastCall = mockUseQuery.mock.calls[mockUseQuery.mock.calls.length - 1];
  const options = lastCall?.[0] as { placeholderData?: unknown } | undefined;
  return options?.placeholderData;
}

describe("AccountsSummary", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    mockInstitutionNames.clear();
    mockBrokerLogos.clear();
  });

  describe("view menu", () => {
    const rowNames = () =>
      screen.getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent);
    const option = (name: string) => screen.getByRole("button", { name });
    const sortOption = (title: string, name: string) =>
      within(screen.getByRole("group", { name: title })).getByRole("button", { name });
    const view = (props: Partial<Parameters<typeof renderAccountsSummary>[0]> = {}) =>
      renderAccountsSummary({
        accounts: [
          createAccount({ id: "ira", name: "IRA", group: "Retirement", platformId: "bank-a" }),
          createAccount({ id: "cash", name: "Cash", platformId: "bank-a" }),
          createAccount({ id: "roth", name: "Roth", group: "Retirement", platformId: "bank-b" }),
          createAccount({ id: "wallet", name: "Wallet" }),
        ],
        valuations: [
          createValuation({ accountId: "ira", totalValue: 100 }),
          createValuation({ accountId: "cash", totalValue: 300 }),
          createValuation({ accountId: "roth", totalValue: 50 }),
          createValuation({ accountId: "wallet", totalValue: 400 }),
        ],
        ...props,
      });

    it("groups by institution, keeps accounts without one on their own, and remembers it", async () => {
      const user = userEvent.setup();
      mockInstitutionNames.set("bank-a", "Alpha Bank").set("bank-b", "Beta Bank");
      const { unmount } = view();
      expect(rowNames()).toEqual(["Retirement", "Wallet", "Cash"]);
      expect(option("Account group")).toHaveAttribute("aria-pressed", "true");

      await user.click(option("Institution"));
      expect(rowNames()).toEqual(["Alpha Bank", "Beta Bank", "Wallet"]);
      expect(screen.getByText("logo:bank-a")).toBeInTheDocument();
      expect(getLastPerformanceScopes()).toEqual([
        { accountIds: ["ira", "cash"] },
        { accountIds: ["roth"] },
        { accountIds: ["wallet"] },
      ]);

      unmount();
      view();
      expect(rowNames()).toEqual(["Alpha Bank", "Beta Bank", "Wallet"]);
    });

    it("gives accounts and institution groups their broker's logo", async () => {
      vi.stubGlobal(
        "Image",
        class {
          onload?: () => void;
          set src(_value: string) {
            queueMicrotask(() => this.onload?.());
          }
        },
      );
      try {
        const user = userEvent.setup();
        mockBrokerLogos.set("bank-a", "https://logos.test/a.png");
        const { container } = view();
        const logos = () =>
          [...container.querySelectorAll("img")].map((image) => image.getAttribute("src"));
        // Cash; the group has its own icon, and Wallet has no institution.
        await waitFor(() => expect(logos()).toEqual(["https://logos.test/a.png"]));

        await user.click(option("Institution"));
        expect(screen.getByText("logo:bank-a:https://logos.test/a.png")).toBeInTheDocument();
        expect(screen.getByText("logo:bank-b")).toBeInTheDocument();
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("opens a group from the keyboard", async () => {
      const user = userEvent.setup();
      view();
      const group = screen.getByRole("button", { name: "Retirement" });
      expect(group).toHaveAttribute("aria-expanded", "false");
      group.focus();
      await user.keyboard("{Enter}");
      expect(group).toHaveAttribute("aria-expanded", "true");
      expect(rowNames()).toEqual(["Retirement", "IRA", "Roth", "Wallet", "Cash"]);
    });

    it("lists every account when nothing groups them", async () => {
      const user = userEvent.setup();
      view();
      await user.click(option("None"));
      expect(rowNames()).toEqual(["Wallet", "Cash", "IRA", "Roth"]);
    });

    it("sorts groups and accounts each by their own choice, groups first", async () => {
      const user = userEvent.setup();
      mockInstitutionNames.set("bank-a", "Zeta Bank").set("bank-b", "Beta Bank");
      view();
      expect(rowNames()).toEqual(["Retirement", "Wallet", "Cash"]);
      await user.click(option("None"));
      await user.click(sortOption("Sort by", "Name"));
      expect(rowNames()).toEqual(["Cash", "IRA", "Roth", "Wallet"]);

      await user.click(option("Account group"));
      expect(rowNames()).toEqual(["Retirement", "Cash", "Wallet"]);
      // Groups keep their own sort, by value until the user picks another.
      await user.click(option("Institution"));
      expect(rowNames()).toEqual(["Zeta Bank", "Beta Bank", "Wallet"]);
      await user.click(sortOption("Sort by", "Name"));
      expect(rowNames()).toEqual(["Beta Bank", "Zeta Bank", "Wallet"]);
      await user.click(option("None"));
      expect(rowNames()).toEqual(["Cash", "IRA", "Roth", "Wallet"]);
    });

    it("puts groups in the user's order, apart from the accounts' order", async () => {
      const user = userEvent.setup();
      mockInstitutionNames.set("bank-a", "Alpha Bank").set("bank-b", "Beta Bank");
      view({
        accountOrder: ["roth", "ira", "cash", "wallet"],
        accountGroupOrder: ["inst:bank-b", "grp:Retirement", "inst:bank-a"],
      });
      await user.click(option("None"));
      await user.click(sortOption("Sort by", "Custom"));
      await user.click(option("Institution"));
      // Groups still by value until the user picks their own order for them.
      expect(rowNames()).toEqual(["Alpha Bank", "Beta Bank", "Wallet"]);
      await user.click(sortOption("Sort by", "Custom"));
      await user.click(screen.getByText("Alpha Bank"));
      expect(rowNames()).toEqual(["Beta Bank", "Alpha Bank", "IRA", "Cash", "Wallet"]);

      await user.click(option("Account group"));
      await user.click(screen.getByText("Retirement"));
      expect(rowNames()).toEqual(["Retirement", "Roth", "IRA", "Cash", "Wallet"]);
    });

    it("offers the groups' sort with two or more groups and the accounts' sort otherwise", async () => {
      const user = userEvent.setup();
      view();
      // One account group: the accounts' sort is what changes the list.
      expect(option("Reorder accounts…")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Reorder groups…" })).toBeNull();

      await user.click(option("Institution"));
      expect(option("Reorder groups…")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Reorder accounts…" })).toBeNull();
      await user.click(sortOption("Sort by", "Name"));

      await user.click(option("None"));
      expect(option("Reorder accounts…")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Reorder groups…" })).toBeNull();
      expect(sortOption("Sort by", "Total Value")).toHaveAttribute("aria-pressed", "true");
    });

    it("offers the accounts' sort when the grouping leaves every account on its own", async () => {
      const user = userEvent.setup();
      view({
        accounts: [
          createAccount({ id: "ira", name: "IRA" }),
          createAccount({ id: "cash", name: "Cash" }),
        ],
      });
      await user.click(option("Institution"));
      expect(rowNames()).toEqual(["Cash", "IRA"]);
      expect(option("Reorder accounts…")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Reorder groups…" })).toBeNull();
    });

    it("saves the order of the visible groups, keeps the others in place, and shows it", async () => {
      const user = userEvent.setup();
      mockInstitutionNames.set("bank-a", "Alpha Bank").set("bank-b", "Beta Bank");
      view({
        accountIds: ["cash", "roth"],
        accountGroupOrder: ["grp:Retirement", "inst:bank-b", "inst:gone"],
      });
      await user.click(option("Institution"));
      await user.click(option("Reorder groups…"));
      // Saved ones first.
      const dialog = screen.getByText(/^reorder-groups:/);
      expect(dialog).toHaveTextContent("reorder-groups:Beta Bank,Alpha Bank");
      expect(within(dialog).getByText("logo:bank-a")).toBeInTheDocument();

      await user.click(dialog);
      expect(mockUpdateSettings).toHaveBeenCalledWith({
        accountGroupOrder: ["grp:Retirement", "inst:bank-a", "inst:gone", "inst:bank-b"],
      });
      expect(sortOption("Sort by", "Custom")).toHaveAttribute("aria-pressed", "true");
      await user.click(option("None"));
      expect(sortOption("Sort by", "Total Value")).toHaveAttribute("aria-pressed", "true");
    });

    it("hides the logos and icons when switched off, and remembers it", async () => {
      const user = userEvent.setup();
      const { unmount } = view();
      expect(screen.getAllByText("group-icon")).not.toHaveLength(0);
      await user.click(screen.getByRole("switch", { name: "Show logos and icons" }));
      expect(screen.queryByText("group-icon")).toBeNull();
      expect(screen.getByText("Retirement")).toBeInTheDocument();
      unmount();
      view();
      expect(screen.queryByText("group-icon")).toBeNull();
    });

    it("saves a new order for every visible account, keeps hidden ones in place, and shows it", async () => {
      const user = userEvent.setup();
      view({ accountIds: ["cash"], accountOrder: ["hidden", "roth"] });
      await user.click(option("None"));
      await user.click(option("Reorder accounts…"));
      await user.click(screen.getByText(/^reorder:/));
      expect(screen.getByText("reorder:Roth,Wallet,Cash,IRA")).toBeInTheDocument();
      expect(mockUpdateSettings).toHaveBeenCalledWith({
        accountOrder: ["hidden", "ira", "cash", "wallet", "roth"],
      });
      expect(sortOption("Sort by", "Custom")).toHaveAttribute("aria-pressed", "true");
    });
  });

  it("keeps a group total unavailable while retaining complete local balances", async () => {
    const user = userEvent.setup();
    renderAccountsSummary({
      accounts: [
        createAccount({ id: "cop", name: "COP account", currency: "COP", group: "FX group" }),
        createAccount({ id: "aed", name: "AED account", currency: "AED", group: "FX group" }),
      ],
      valuations: [],
      currentValuations: [
        createCurrentValuation({
          accountId: "cop",
          accountCurrency: "COP",
          baseCurrency: "AED",
          valueStatus: "unavailable",
          accountValueStatus: "complete",
          totalValue: 100000,
          totalValueBase: 0,
        }),
        createCurrentValuation({
          accountId: "aed",
          accountCurrency: "AED",
          baseCurrency: "AED",
          totalValue: 20,
          totalValueBase: 20,
        }),
      ],
    });
    expect(screen.getByText("N/A")).toBeInTheDocument();
    expect(screen.queryByText("value:AED:20")).not.toBeInTheDocument();
    await user.click(screen.getByText("FX group"));
    expect(screen.getByText("value:COP:100000")).toBeInTheDocument();
  });

  it("requests performance for visible grouped dashboard rows only", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "group-a-1", name: "Group A One", group: "Group A" }),
        createAccount({ id: "group-a-2", name: "Group A Two", group: "Group A" }),
        createAccount({ id: "standalone", name: "Standalone" }),
        createAccount({ id: "single-group", name: "Single Group", group: "Single Group" }),
      ],
      valuations: [
        createValuation({ accountId: "group-a-1", totalValue: 100 }),
        createValuation({ accountId: "group-a-2", totalValue: 200 }),
        createValuation({ accountId: "standalone", totalValue: 300 }),
        createValuation({ accountId: "single-group", totalValue: 400 }),
      ],
    });

    // "Single Group" is a group of one, so it gets a group scope rather than being
    // flattened into a standalone row.
    expect(getLastPerformanceScopes()).toEqual([
      { accountIds: ["group-a-1", "group-a-2"] },
      { accountIds: ["single-group"] },
      { accountIds: ["standalone"] },
    ]);

    await user.click(screen.getByText("Group A"));

    expect(getLastPerformanceScopes()).toEqual([
      { accountIds: ["group-a-1", "group-a-2"] },
      { accountIds: ["group-a-1"] },
      { accountIds: ["group-a-2"] },
      { accountIds: ["single-group"] },
      { accountIds: ["standalone"] },
    ]);
  });

  it("renders a group row for a group with a single account", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "solo", name: "Solo Account", group: "Solo Group" })],
      valuations: [createValuation({ accountId: "solo", totalValue: 400 })],
    });

    // The group header renders instead of a bare account link, so group-wide stats stay visible.
    expect(screen.getByText("Solo Group")).toBeInTheDocument();
    expect(screen.queryByText("Solo Account")).not.toBeInTheDocument();
  });

  it("draws account and group cards without a backdrop filter", async () => {
    const user = userEvent.setup();

    const { container } = renderAccountsSummary({
      accounts: [
        createAccount({ id: "group-a-1", name: "Group A One", group: "Group A" }),
        createAccount({ id: "group-a-2", name: "Group A Two", group: "Group A" }),
        createAccount({ id: "standalone", name: "Standalone" }),
      ],
      valuations: [
        createValuation({ accountId: "group-a-1", totalValue: 100 }),
        createValuation({ accountId: "group-a-2", totalValue: 200 }),
        createValuation({ accountId: "standalone", totalValue: 300 }),
      ],
    });
    await user.click(screen.getByText("Group A"));

    expect(screen.getByText("Group A One")).toBeInTheDocument();
    expect(screen.getByText("Standalone")).toBeInTheDocument();
    expect(container.querySelector('[class*="backdrop-"]')).toBeNull();
  });

  it("counts hidden accounts in group totals without rendering them", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "visible", name: "Visible Account", group: "Brokerage" }),
        createAccount({
          id: "hidden",
          name: "Hidden Account",
          group: "Brokerage",
          isActive: false,
        }),
      ],
      valuations: [
        createValuation({ accountId: "visible", totalValue: 100, totalValueBase: 100 }),
        createValuation({ accountId: "hidden", totalValue: 25, totalValueBase: 25 }),
      ],
      performanceByScopeKey: {
        "accounts:hidden,visible": { pnl: 40, returnValue: 0.4 },
      },
    });

    // The component must opt out of the hook's default active-only filtering, or hidden
    // accounts never reach the grouping logic at all.
    expect(mockUseAccounts).toHaveBeenCalledWith(expect.objectContaining({ filterActive: false }));

    // Hidden accounts stay in the group's scope, so their gain history is not dropped.
    expect(getLastPerformanceScopes()).toContainEqual({ accountIds: ["visible", "hidden"] });

    // Group value spans both members: 100 visible + 25 hidden. Only the group row can show
    // this total, since the sole visible account is worth 100.
    expect(screen.getByText("Brokerage")).toBeInTheDocument();
    expect(screen.getByText("value:USD:125")).toBeInTheDocument();

    // But the hidden account never appears as a row, expanded or not.
    expect(screen.queryByText("Hidden Account")).not.toBeInTheDocument();
    await user.click(screen.getByText("Brokerage"));
    expect(screen.queryByText("Hidden Account")).not.toBeInTheDocument();
    expect(screen.getByText("Visible Account")).toBeInTheDocument();
  });

  it("lists an account left out of Investments only where the user picked it", async () => {
    const accounts = [
      createAccount({ id: "broker", name: "Broker", group: undefined }),
      createAccount({
        id: "emergency",
        name: "Emergency fund",
        group: undefined,
        meta: '{"includeIn":{"investments":false}}',
      }),
    ];
    const valuations = accounts.map(({ id }) => createValuation({ accountId: id }));

    const { unmount } = renderAccountsSummary({ accounts, valuations });
    expect(await screen.findByText("Broker")).toBeInTheDocument();
    expect(screen.queryByText("Emergency fund")).not.toBeInTheDocument();
    unmount();

    // A portfolio counts what it holds, so its list shows the account too.
    renderAccountsSummary({ accounts, valuations, accountIds: ["broker", "emergency"] });
    expect(await screen.findByText("Emergency fund")).toBeInTheDocument();
  });

  it("keeps a group visible when all but one member is hidden", () => {
    renderAccountsSummary({
      accounts: [
        createAccount({ id: "left", name: "Still Visible", group: "Brokerage" }),
        createAccount({ id: "gone", name: "Now Hidden", group: "Brokerage", isActive: false }),
      ],
      valuations: [
        createValuation({ accountId: "left", totalValue: 100 }),
        createValuation({ accountId: "gone", totalValue: 0 }),
      ],
    });

    expect(screen.getByText("Brokerage")).toBeInTheDocument();
  });

  it("keeps standalone account values visible while performance is loading", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "live-account", name: "Live Account" })],
      valuations: [
        createValuation({
          accountId: "live-account",
          totalValue: 125,
          totalValueBase: 125,
        }),
      ],
      isPerformanceLoading: true,
    });

    const row = screen.getByText("Live Account").closest("a");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("value:USD:125")).toBeInTheDocument();
    expect(
      within(row as HTMLElement).getByTestId("account-summary-performance-placeholder"),
    ).toBeInTheDocument();
    expect(getLastPerformanceQueryPlaceholderData()).toBe(keepPreviousData);
  });

  it("shows consistent secondary metrics for expanded grouped child rows", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "a-positive", name: "Positive Gain", group: "Brokerage" }),
        createAccount({ id: "a-zero", name: "Zero Gain", group: "Brokerage" }),
        createAccount({ id: "a-missing", name: "Missing Valuation", group: "Brokerage" }),
      ],
      valuations: [
        createValuation({
          accountId: "a-positive",
          totalValue: 110,
          netContribution: 100,
          investmentMarketValue: 110,
          costBasis: 100,
        }),
        createValuation({
          accountId: "a-zero",
          totalValue: 100,
          netContribution: 100,
          investmentMarketValue: 100,
          costBasis: 100,
        }),
      ],
      performanceByAccountId: {
        "a-positive": {
          pnl: 10,
          returnValue: 0.1,
        },
        "a-zero": {
          pnl: 0,
          returnValue: 0,
        },
      },
      performanceByScopeKey: {
        "accounts:a-missing,a-positive,a-zero": {
          pnl: 17,
          returnValue: 0.07,
        },
      },
    });

    expect(screen.getByText("gain-amount:USD:true:17")).toBeInTheDocument();
    expect(screen.getByText("gain-percent:0.07")).toBeInTheDocument();

    await user.click(screen.getByText("Brokerage"));

    expect(screen.getAllByTestId("account-summary-secondary-metric")).toHaveLength(4);

    const positiveRow = screen.getByText("Positive Gain").closest("a");
    expect(positiveRow).not.toBeNull();
    expect(within(positiveRow as HTMLElement).getByText("value:USD:110")).toBeInTheDocument();
    expect(
      within(positiveRow as HTMLElement).getByText("gain-amount:USD:true:10"),
    ).toBeInTheDocument();
    expect(within(positiveRow as HTMLElement).getByText("gain-percent:0.1")).toBeInTheDocument();

    const zeroRow = screen.getByText("Zero Gain").closest("a");
    expect(zeroRow).not.toBeNull();
    expect(within(zeroRow as HTMLElement).getByText("value:USD:100")).toBeInTheDocument();
    expect(within(zeroRow as HTMLElement).getByText("gain-amount:USD:true:0")).toBeInTheDocument();
    expect(within(zeroRow as HTMLElement).getByText("gain-percent:0")).toBeInTheDocument();

    const missingRow = screen.getByText("Missing Valuation").closest("a");
    expect(missingRow).not.toBeNull();
    expect(within(missingRow as HTMLElement).getByText("value:USD:0")).toBeInTheDocument();
    expect(
      within(missingRow as HTMLElement).getByTestId("account-summary-secondary-placeholder"),
    ).toHaveTextContent("-");
  });

  it("uses current account valuations for displayed account values instead of stale daily valuations", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "live-account", name: "Live Account" })],
      valuations: [
        createValuation({
          accountId: "live-account",
          totalValue: 100,
          totalValueBase: 100,
        }),
      ],
      currentValuations: [
        createCurrentValuation({
          accountId: "live-account",
          totalValue: 125,
          totalValueBase: 125,
        }),
      ],
      performanceByAccountId: {
        "live-account": {
          pnl: 25,
          returnValue: 0.25,
        },
      },
    });

    const row = screen.getByText("Live Account").closest("a");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("value:USD:125")).toBeInTheDocument();
    expect(within(row as HTMLElement).queryByText("value:USD:100")).not.toBeInTheDocument();
    expect(within(row as HTMLElement).getByText("gain-percent:0.25")).toBeInTheDocument();
  });

  it("labels a card whose chosen return method is unavailable", () => {
    // A holdings account over its full history has no TWR: its return on cost stands in.
    renderAccountsSummary({
      accounts: [createAccount({ id: "held", name: "Held Account" })],
      valuations: [createValuation({ accountId: "held", totalValue: 112, totalValueBase: 112 })],
      currentValuations: [
        createCurrentValuation({ accountId: "held", totalValue: 112, totalValueBase: 112 }),
      ],
      performanceByAccountId: {
        held: {
          pnl: 12,
          returnValue: null,
          returns: {
            twr: { unavailableReason: "TWR unavailable for holdings-only scopes." },
            moneyWeighted: { unavailableReason: "MWR unavailable." },
            returnOnCost: { period: 0.12 },
          },
        },
      },
    });

    const row = screen.getByText("Held Account").closest("a");
    expect(within(row as HTMLElement).getByText("gain-percent:0.12")).toBeInTheDocument();
    expect(within(row as HTMLElement).getByText("ROI")).toBeInTheDocument();
  });

  it("shows a foreign-currency account's own gain and return, as its page does", () => {
    renderAccountsSummary({
      accounts: [
        createAccount({ id: "cad-account", name: "CAD Account", currency: "CAD" }),
        createAccount({ id: "usd-account", name: "USD Account" }),
      ],
      valuations: [
        createValuation({
          accountId: "cad-account",
          accountCurrency: "CAD",
          baseCurrency: "USD",
          totalValue: 150,
          totalValueBase: 120,
          fxRateToBase: 0.8,
        }),
        createValuation({ accountId: "usd-account", totalValue: 200 }),
      ],
      performanceByAccountId: {
        "cad-account": { pnl: 10, returnValue: 0.08 },
        "usd-account": { pnl: 5, returnValue: 0.03 },
      },
    });

    // The foreign account asks for its own currency; the base one asks as before.
    expect(getLastPerformanceScopes()).toEqual(
      expect.arrayContaining([
        { accountIds: ["cad-account"], reportingCurrency: "account" },
        { accountIds: ["usd-account"] },
      ]),
    );

    const row = screen.getByText("CAD Account").closest("a");
    expect(row).not.toBeNull();
    // Value, gain and return are all the account's own, in CAD.
    expect(within(row as HTMLElement).getByText("value:CAD:150")).toBeInTheDocument();
    expect(within(row as HTMLElement).queryByText("value:USD:120")).not.toBeInTheDocument();
    expect(within(row as HTMLElement).getByText("gain-amount:CAD:true:10")).toBeInTheDocument();
    expect(within(row as HTMLElement).getByText("gain-percent:0.08")).toBeInTheDocument();

    const usdRow = screen.getByText("USD Account").closest("a");
    expect(within(usdRow as HTMLElement).getByText("gain-amount:USD:true:5")).toBeInTheDocument();
    expect(within(usdRow as HTMLElement).getByText("gain-percent:0.03")).toBeInTheDocument();
  });

  it("shows a foreign-currency account's own gain without today's rate", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "cad-account", name: "CAD Account", currency: "CAD" })],
      valuations: [],
      currentValuations: [
        createCurrentValuation({
          accountId: "cad-account",
          accountCurrency: "CAD",
          baseCurrency: "USD",
          totalValue: 150,
          totalValueBase: 120,
          fxRateToBase: null,
        }),
      ],
      performanceByAccountId: {
        "cad-account": {
          pnl: 10,
          returnValue: 0.08,
        },
      },
    });

    const row = screen.getByText("CAD Account").closest("a");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("gain-amount:CAD:true:10")).toBeInTheDocument();
    expect(within(row as HTMLElement).getByText("gain-percent:0.08")).toBeInTheDocument();
  });

  it("asks a foreign account's group in the base currency and the account in its own", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "cad-account", name: "CAD Account", currency: "CAD", group: "Mixed" }),
        createAccount({ id: "usd-account", name: "USD Account", group: "Mixed" }),
      ],
      valuations: [
        createValuation({ accountId: "cad-account", accountCurrency: "CAD", totalValue: 150 }),
        createValuation({ accountId: "usd-account", totalValue: 200 }),
      ],
    });

    await user.click(screen.getByText("Mixed"));

    expect(getLastPerformanceScopes()).toEqual([
      { accountIds: ["cad-account", "usd-account"] },
      { accountIds: ["cad-account"], reportingCurrency: "account" },
      { accountIds: ["usd-account"] },
    ]);
  });

  it("keeps bad-data warnings for foreign-currency accounts without a return", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "cad-account", name: "CAD Account", currency: "CAD" })],
      valuations: [
        createValuation({
          accountId: "cad-account",
          accountCurrency: "CAD",
          baseCurrency: "USD",
          totalValue: 150,
          totalValueBase: 110,
        }),
      ],
      performanceByAccountId: {
        "cad-account": {
          pnl: 10,
          returnValue: null,
        },
      },
    });

    const row = screen.getByText("CAD Account").closest("a");
    expect(row).not.toBeNull();
    expect(within(row as HTMLElement).getByText("value:CAD:150")).toBeInTheDocument();
    expect(within(row as HTMLElement).queryByText(/^gain-amount:/)).not.toBeInTheDocument();
    expect(
      within(row as HTMLElement).getByText(
        "Return % unavailable - activity history may be inconsistent.",
      ),
    ).toBeInTheDocument();
  });

  it("keeps a foreign account's last figure while it waits for a recalculation", async () => {
    const pendingReturns = {
      twr: { unavailableReasonCode: "ACCOUNT_PERFORMANCE_PENDING" },
      moneyWeighted: { unavailableReasonCode: "ACCOUNT_PERFORMANCE_PENDING" },
      returnOnCost: { unavailableReasonCode: "ACCOUNT_PERFORMANCE_PENDING" },
    };
    // What the cache held for the same request before this read.
    const last = createPerformanceResult({ pnl: 10, returnValue: 0.08 });
    const usdBefore = createPerformanceResult({ pnl: 4, returnValue: 0.02 });
    vi.mocked(useQueryClient).mockReturnValue({
      getQueryData: vi.fn(() => ({
        "accounts:cad-account|account": last,
        "accounts:usd-account": usdBefore,
      })),
    } as unknown as ReturnType<typeof useQueryClient>);
    renderAccountsSummary({
      accounts: [
        createAccount({ id: "cad-account", name: "CAD Account", currency: "CAD" }),
        createAccount({ id: "usd-account", name: "USD Account" }),
      ],
      valuations: [
        createValuation({
          accountId: "cad-account",
          accountCurrency: "CAD",
          baseCurrency: "USD",
          totalValue: 150,
          totalValueBase: 120,
        }),
        createValuation({ accountId: "usd-account", totalValue: 200 }),
      ],
      performanceByAccountId: {
        "cad-account": { pnl: null, returnValue: null, returns: pendingReturns },
        "usd-account": { pnl: 5, returnValue: 0.03 },
      },
    });

    // With no earlier figure, the card waits as it does while loading.
    const row = screen.getByText("CAD Account").closest("a") as HTMLElement;
    expect(within(row).getByTestId("account-summary-performance-placeholder")).toBeInTheDocument();
    expect(within(row).queryByText(/^gain-amount:/)).not.toBeInTheDocument();

    // A read in flight when the recalculation ends is read again, as on the account page.
    const options = mockUseQuery.mock.calls.at(-1)?.[0] as unknown as {
      queryFn: (context: { queryKey: unknown[] }) => Promise<PerformanceSummaryMap>;
      queryKey: unknown[];
      meta?: Record<string, unknown>;
      staleTime: unknown;
    };
    expect(options.meta).toEqual({ accountPerformance: true });

    // A later read for the same request keeps the figure it had.
    const next = await options.queryFn({ queryKey: options.queryKey });
    expect(next["accounts:cad-account|account"]).toBe(last);
    // Scopes that are not waiting take the new figures.
    expect(next["accounts:usd-account"].summary?.amount).toBe(5);

    // A read still waiting is never fresh, so a later visit reads it again.
    const staleTime = options.staleTime as (query: { state: { data: unknown } }) => number;
    const waiting = createPerformanceResult({ returns: pendingReturns });
    expect(staleTime({ state: { data: { "accounts:cad-account|account": waiting } } })).toBe(0);
    expect(staleTime({ state: { data: next } })).toBe(30 * 1000);
  });

  it("keeps the group header behavior unchanged when grouped totals have zero gain", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "a-one", name: "Account One", group: "Cash Group" }),
        createAccount({ id: "a-two", name: "Account Two", group: "Cash Group" }),
      ],
      valuations: [
        createValuation({
          accountId: "a-one",
          totalValue: 100,
          netContribution: 100,
        }),
        createValuation({
          accountId: "a-two",
          totalValue: 200,
          netContribution: 200,
        }),
      ],
      performanceByAccountId: {
        "a-one": {
          pnl: 0,
          returnValue: 0,
        },
        "a-two": {
          pnl: 0,
          returnValue: 0,
        },
      },
    });

    expect(screen.queryByTestId("account-summary-secondary-metric")).not.toBeInTheDocument();

    await user.click(screen.getByText("Cash Group"));

    expect(screen.getAllByTestId("account-summary-secondary-metric")).toHaveLength(2);
  });

  it("preserves bad-data warning behavior while keeping a placeholder slot for nested rows", async () => {
    const user = userEvent.setup();

    renderAccountsSummary({
      accounts: [
        createAccount({ id: "a-bad", name: "Bad Data", group: "Brokerage" }),
        createAccount({ id: "a-good", name: "Good Data", group: "Brokerage" }),
      ],
      valuations: [
        createValuation({
          accountId: "a-bad",
          totalValue: 125,
        }),
        createValuation({
          accountId: "a-good",
          totalValue: 150,
        }),
      ],
      performanceByAccountId: {
        "a-bad": {
          pnl: 25,
          returnValue: null,
        },
        "a-good": {
          pnl: 50,
          returnValue: 0.5,
        },
      },
    });

    await user.click(screen.getByText("Brokerage"));

    const badRow = screen.getByText("Bad Data").closest("a");
    expect(badRow).not.toBeNull();
    expect(within(badRow as HTMLElement).getByTestId("account-summary-secondary-placeholder"));
    expect(
      within(badRow as HTMLElement).queryByText("gain-amount:USD:true:25"),
    ).not.toBeInTheDocument();

    expect(within(badRow as HTMLElement).getByText(/return % unavailable/i)).toBeInTheDocument();
  });

  it("uses holdings-mode copy when a holdings account has unavailable return percent", () => {
    renderAccountsSummary({
      accounts: [
        createAccount({
          id: "holdings-account",
          name: "Holdings Account",
          trackingMode: "HOLDINGS",
        }),
      ],
      valuations: [
        createValuation({
          accountId: "holdings-account",
          totalValue: 125,
        }),
      ],
      performanceByAccountId: {
        "holdings-account": {
          pnl: 25,
          returnValue: null,
        },
      },
    });

    const row = screen.getByText("Holdings Account").closest("a");
    expect(row).not.toBeNull();
    expect(
      within(row as HTMLElement).getByText(
        "Return % unavailable - missing cost basis or starting holdings value.",
      ),
    ).toBeInTheDocument();
    expect(
      within(row as HTMLElement).queryByText(/activity history may be inconsistent/i),
    ).not.toBeInTheDocument();
  });

  it("does not flag normal transaction-mode not-applicable details as dashboard warnings", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "td-invest", name: "TD Invest" })],
      valuations: [
        createValuation({
          accountId: "td-invest",
          totalValue: 29548.37,
        }),
      ],
      performanceByAccountId: {
        "td-invest": {
          pnl: 2522.37,
          returnValue: 0.0933,
          dataQuality: {
            status: "ok",
            warnings: [],
            notApplicableReasons: [
              "Value return unavailable for transaction-mode scopes; use TWR or IRR.",
            ],
          },
        },
      },
    });

    expect(screen.getByText("TD Invest")).toBeInTheDocument();
    expect(screen.getByText("gain-percent:0.0933")).toBeInTheDocument();
    expect(
      screen.queryByText(/value return unavailable for transaction-mode/i),
    ).not.toBeInTheDocument();
  });

  it("does not show backend performance warnings on dashboard rows", () => {
    renderAccountsSummary({
      accounts: [createAccount({ id: "business", name: "Business Investment" })],
      valuations: [
        createValuation({
          accountId: "business",
          totalValue: 71438.32,
        }),
      ],
      performanceByAccountId: {
        business: {
          pnl: -17013.7,
          returnValue: -0.1923,
          dataQuality: {
            status: "partial",
            warnings: ["Backend performance warning that belongs outside dashboard rows."],
            notApplicableReasons: [],
          },
        },
      },
    });

    expect(screen.getByText("Business Investment")).toBeInTheDocument();
    expect(screen.getByText("gain-percent:-0.1923")).toBeInTheDocument();
    expect(screen.queryByText(/backend performance warning/i)).not.toBeInTheDocument();
  });
  it("filters both displayed accounts and performance scopes by portfolio membership", () => {
    renderAccountsSummary({
      accountIds: ["included"],
      accounts: [
        createAccount({ id: "included", name: "Included account" }),
        createAccount({ id: "excluded", name: "Excluded account" }),
      ],
      valuations: [
        createValuation({ accountId: "included", totalValue: 10 }),
        createValuation({ accountId: "excluded", totalValue: 20 }),
      ],
    });
    expect(screen.getByText("Included account")).toBeInTheDocument();
    expect(screen.queryByText("Excluded account")).not.toBeInTheDocument();
    expect(mockUseCurrentAccountValuations).toHaveBeenCalledWith(["included"], expect.anything());
    const options = mockUseQuery.mock.calls.at(-1)?.[0];
    expect(options?.queryKey).toContainEqual([{ accountIds: ["included"] }]);
  });

  it("offers portfolio management when none of its members are eligible for reporting", () => {
    renderAccountsSummary({
      accountIds: ["archived"],
      accounts: [createAccount({ id: "active", name: "Active account" })],
      valuations: [createValuation({ accountId: "active", totalValue: 10 })],
    });
    expect(screen.queryByText("Active account")).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Add your first account/ })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Manage portfolios/ })).toHaveAttribute(
      "href",
      "/settings/portfolios",
    );
  });

  it("does not treat an empty selected membership as all accounts", () => {
    renderAccountsSummary({
      accountIds: [],
      accounts: [createAccount({ name: "Excluded account" })],
      valuations: [],
    });
    expect(screen.queryByText("Excluded account")).not.toBeInTheDocument();
    expect(mockUseCurrentAccountValuations).toHaveBeenCalledWith([], expect.anything());
  });
});
