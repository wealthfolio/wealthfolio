import { cloneElement, useImperativeHandle } from "react";
import { getHoldingsList, searchActivities } from "@/adapters";
import type { ActionPaletteGroup } from "@/components/action-palette";
import { useAccounts } from "@/hooks/use-accounts";
import { useRecalculatePortfolioMutation } from "@/hooks/use-calculate-portfolio";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import { BackendError } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import { ActivityType } from "@/lib/constants";
import type {
  Account,
  AccountValuation,
  ActivityDetails,
  CurrentAccountValuation,
  Holding,
  PerformanceResult,
  Settings,
} from "@/lib/types";
import { AccountType } from "@/lib/types";
import { ActivityForm } from "@/pages/activity/components/activity-form";
import ActivityTable from "@/pages/activity/components/activity-table/activity-table";
import { useActivitySearch } from "@/pages/activity/hooks/use-activity-search";
import { useCalculatePerformanceHistory } from "@/pages/performance/hooks/use-performance-data";
import { useQuery } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import AccountMetrics from "./account-metrics";
import AccountPage from "./account-page";

const navigate = vi.hoisted(() => vi.fn());

vi.mock("@/adapters", () => ({
  getContributionLimit: vi.fn(),
  getHoldingsList: vi.fn(),
  getSnapshots: vi.fn(),
  searchActivities: vi.fn(),
}));

vi.mock("@/components/action-palette", () => ({
  ActionPalette: ({ groups }: { groups: ActionPaletteGroup[] }) =>
    groups
      .flatMap(({ items }) => items)
      .map(({ label, onClick }) => (
        <button key={label} onClick={onClick}>
          {label}
        </button>
      )),
}));

vi.mock("@/pages/settings/accounts/components/account-edit-modal", () => ({
  AccountEditModal: ({
    account,
    open,
    onClose,
  }: {
    account?: Account;
    open?: boolean;
    onClose?: () => void;
  }) => open && <button onClick={onClose}>{`editing:${account?.id}`}</button>,
}));

const updateAccount = vi.hoisted(() => vi.fn());
vi.mock("@/pages/settings/accounts/components/use-account-mutations", () => ({
  useAccountMutations: () => ({ updateAccountMutation: { mutate: updateAccount } }),
}));
vi.mock("@/pages/settings/accounts/components/archive-account-dialog", () => ({
  ArchiveAccountDialog: ({ open, onConfirm }: { open: boolean; onConfirm: () => void }) =>
    open && <button onClick={onConfirm}>confirm-archive</button>,
}));

vi.mock("@/components/history-chart", () => ({
  HistoryChart: () => <div>history-chart</div>,
}));

vi.mock("@/components/privacy-toggle", () => ({
  PrivacyToggle: () => <button>privacy-toggle</button>,
}));

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: vi.fn(),
}));

vi.mock("@/hooks/use-calculate-portfolio", () => ({
  useRecalculatePortfolioMutation: vi.fn(),
}));

vi.mock("@/hooks/use-current-account-valuations", () => ({
  useCurrentValuation: vi.fn(),
}));

vi.mock("@/hooks/use-institutions", () => ({ useBrokerLogos: () => new Map() }));

vi.mock("@/hooks/use-platform", () => ({
  useIsMobileViewport: vi.fn(),
}));

vi.mock("@/hooks/use-valuation-history", () => ({
  useValuationHistory: vi.fn(),
}));

vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: vi.fn(),
}));

vi.mock("@/pages/activity/components/activity-date-sheet", () => ({
  ActivityDateSheet: () => <div>activity-date-sheet</div>,
}));

vi.mock("@/pages/activity/components/activity-delete-modal", () => ({
  ActivityDeleteModal: () => <div>activity-delete-modal</div>,
}));

vi.mock("@/pages/activity/components/activity-form", () => ({
  ActivityForm: vi.fn(() => <div>activity-form</div>),
}));

vi.mock("@/pages/activity/components/activity-pagination", () => ({
  ActivityPagination: () => <div>activity-pagination</div>,
}));

vi.mock("@/pages/activity/components/activity-table/activity-table", () => ({
  default: vi.fn(() => <div>activity-table</div>),
}));

vi.mock("@/pages/activity/components/activity-table/activity-table-mobile", () => ({
  default: () => <div>activity-table-mobile</div>,
}));

vi.mock("@/pages/activity/components/forms/bulk-holdings-modal", () => ({
  BulkHoldingsModal: () => <div>bulk-holdings-modal</div>,
}));

vi.mock("@/pages/activity/components/mobile-forms/mobile-activity-form", () => ({
  MobileActivityForm: () => <div>mobile-activity-form</div>,
}));

vi.mock("@/pages/activity/hooks/use-activity-list-display", () => ({
  useActivityListDisplay: () => [{ account: true, price: false }, vi.fn()],
}));

vi.mock("@/pages/activity/hooks/use-activity-action-dialogs", () => ({
  useActivityActionDialogs: () => ({
    selectedActivity: undefined,
    formOpen: false,
    deleteDialogOpen: false,
    isDeleting: false,
    openForm: vi.fn(),
    closeForm: vi.fn(),
    requestDelete: vi.fn(),
    cancelDelete: vi.fn(),
    confirmDelete: vi.fn(),
    duplicateActivity: vi.fn(),
  }),
}));

vi.mock("@/pages/activity/hooks/use-activity-search", () => ({
  useActivitySearch: vi.fn(() => ({
    mode: "infinite",
    data: [],
    totalRowCount: 0,
    fetchNextPage: vi.fn(),
    hasNextPage: false,
    isFetching: false,
    isFetchingNextPage: false,
    isLoading: false,
    refetch: vi.fn(),
  })),
}));

const spendingSettings = vi.hoisted(() => ({
  isEnabled: false,
  isLoading: false,
  accountIds: [] as string[],
}));
vi.mock("@/features/spending/hooks/use-spending-settings", () => ({
  useSpendingSettings: () => spendingSettings,
}));
const openAddForm = vi.hoisted(() => vi.fn());
vi.mock("@/features/spending/components/spending-transactions-tab", () => ({
  SpendingTransactionsTab: ({
    accountId,
    action,
    ref,
  }: {
    accountId?: string;
    action?: React.ReactNode;
    ref?: React.Ref<{ openAddForm: () => void }>;
  }) => {
    useImperativeHandle(ref, () => ({ openAddForm }));
    return (
      <div data-testid="spending-list" data-account={accountId}>
        {action}
      </div>
    );
  },
}));

vi.mock("./credit-card-overview", () => ({
  CreditCardOverview: ({ account }: { account: Account }) => (
    <div data-testid="credit-card-overview">{account.id}</div>
  ),
}));

vi.mock("@/pages/dashboard/portfolio-update-trigger", () => ({
  PortfolioUpdateTrigger: ({
    children,
    lastCalculatedAt,
    notices,
  }: {
    children: React.ReactNode;
    lastCalculatedAt?: string;
    notices?: string[];
  }) => (
    <div data-testid="account-update-trigger">
      <div data-testid="account-as-of">{lastCalculatedAt ?? ""}</div>
      <div data-testid="account-notices">{JSON.stringify(notices ?? [])}</div>
      {children}
    </div>
  ),
}));

vi.mock("@/pages/holdings/components/holdings-edit-mode", () => ({
  HoldingsEditMode: () => <div>holdings-edit-mode</div>,
}));

// The popover has its own tests; here only the result the page hands it.
vi.mock("@/components/return-percent", () => ({
  ReturnPercent: ({ result }: { result: PerformanceResult | null }) => (
    <span>{result ? `return-percent:${result.returns.twr.period}` : "return-percent:none"}</span>
  ),
}));

vi.mock("@/pages/performance/hooks/use-performance-data", () => ({
  useCalculatePerformanceHistory: vi.fn(),
}));

vi.mock("@tanstack/react-query", () => ({
  useQuery: vi.fn(),
}));

vi.mock("@wealthfolio/ui", async () => {
  const { getInitialIntervalData } =
    await import("@wealthfolio/ui/components/financial/interval-selector");
  const Icon = () => <span>icon</span>;
  const Passthrough = ({ children }: { children?: React.ReactNode }) => <>{children}</>;

  return {
    getInitialIntervalData,
    AnimatedToggleGroup: ({
      items,
      onValueChange,
    }: {
      items?: { value: string; label: string }[];
      onValueChange?: (value: string) => void;
    }) => (
      <div>
        {items?.map((item) => (
          <button key={item.value} type="button" onClick={() => onValueChange?.(item.value)}>
            {item.label}
          </button>
        ))}
      </div>
    ),
    Card: Passthrough,
    CardContent: Passthrough,
    CardHeader: Passthrough,
    CardTitle: Passthrough,
    GainAmount: ({ value, currency }: { value: number; currency: string }) => (
      <span data-currency={currency}>{`gain-amount:${value}`}</span>
    ),
    GainPercent: ({ value }: { value: number }) => <span>{`gain-percent:${value}`}</span>,
    Icons: {
      Activity: Icon,
      ArrowRight: Icon,
      Bitcoin: Icon,
      Briefcase: Icon,
      Check: Icon,
      ChevronDown: Icon,
      Clock: Icon,
      CreditCard: Icon,
      DollarSign: Icon,
      ExternalLink: Icon,
      History: Icon,
      Holdings: Icon,
      Import: Icon,
      Pencil: Icon,
      Plus: Icon,
    },
    IntervalSelector: ({ onIntervalSelect }: { onIntervalSelect: (code: "ALL") => void }) => (
      <button onClick={() => onIntervalSelect("ALL")}>All time</button>
    ),
    Page: Passthrough,
    PageContent: Passthrough,
    PageHeader: ({
      children,
      actions,
    }: {
      children?: React.ReactNode;
      actions?: React.ReactNode;
    }) => (
      <header>
        {children}
        {actions}
      </header>
    ),
    PrivacyAmount: ({ value, currency }: { value: number; currency: string }) => (
      <span>{`value:${currency}:${value}`}</span>
    ),
    Skeleton: () => <div>loading</div>,
    Tooltip: Passthrough,
    TooltipContent: Passthrough,
    TooltipProvider: Passthrough,
    TooltipTrigger: ({
      children,
      render,
    }: {
      children?: React.ReactNode;
      render?: React.ReactElement;
    }) => (render ? cloneElement(render, undefined, children) : <>{children}</>),
    buttonVariants: () => "",
  };
});

vi.mock("@wealthfolio/ui/components/ui/button", () => ({
  Button: ({
    children,
    render,
    ...props
  }: React.ButtonHTMLAttributes<HTMLButtonElement> & {
    render?: React.ReactElement;
    children?: React.ReactNode;
  }) => (render ? cloneElement(render, props, children) : <button {...props}>{children}</button>),
}));

vi.mock("@wealthfolio/ui/components/ui/command", () => ({
  Command: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  CommandEmpty: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  CommandGroup: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  CommandInput: () => <input aria-label="command-input" />,
  CommandItem: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  CommandList: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
}));

vi.mock("@wealthfolio/ui/components/ui/popover", () => ({
  Popover: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  PopoverContent: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  PopoverTrigger: ({ children }: { children?: React.ReactNode }) => <>{children}</>,
}));

vi.mock("@wealthfolio/ui/components/ui/scroll-area", () => ({
  ScrollArea: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
}));

vi.mock("@wealthfolio/ui/components/ui/sheet", () => ({
  Sheet: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  SheetContent: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  SheetDescription: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  SheetHeader: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  SheetTitle: ({ children }: { children?: React.ReactNode }) => <div>{children}</div>,
  SheetTrigger: ({ children }: { children?: React.ReactNode }) => <>{children}</>,
}));

vi.mock("react-router-dom", async () => {
  const actual = await vi.importActual<typeof import("react-router-dom")>("react-router-dom");
  const react = await vi.importActual<typeof import("react")>("react");
  return {
    ...actual,
    Link: ({
      children,
      to,
      ...props
    }: React.AnchorHTMLAttributes<HTMLAnchorElement> & {
      children?: React.ReactNode;
      to: string;
    }) => (
      <a href={to} {...props}>
        {children}
      </a>
    ),
    useNavigate: () => navigate,
    useParams: () => ({ id: "account-1" }),
    useSearchParams: () => {
      const [params, setParams] = react.useState(() => new URLSearchParams());
      const setSearchParams: import("react-router-dom").SetURLSearchParams = (nextInit) => {
        setParams((current) =>
          actual.createSearchParams(typeof nextInit === "function" ? nextInit(current) : nextInit),
        );
      };
      return [params, setSearchParams] as const;
    },
  };
});

vi.mock("./account-contribution-limit", () => ({
  AccountContributionLimit: () => <div>contribution-limit</div>,
}));

vi.mock("./account-holdings", () => ({
  default: () => <div>account-holdings</div>,
}));

vi.mock("./account-metrics", () => ({
  default: vi.fn(() => <div>account-metrics</div>),
}));

vi.mock("./account-snapshot-history", () => ({
  default: () => <div>snapshot-history</div>,
}));

const mockUseAccounts = vi.mocked(useAccounts);
const mockUseCurrentValuation = vi.mocked(useCurrentValuation);
const mockUseIsMobileViewport = vi.mocked(useIsMobileViewport);
const mockUseValuationHistory = vi.mocked(useValuationHistory);
const mockUseSettingsContext = vi.mocked(useSettingsContext);
const mockUseCalculatePerformanceHistory = vi.mocked(useCalculatePerformanceHistory);
const mockUseActivitySearch = vi.mocked(useActivitySearch);
const mockActivityForm = vi.mocked(ActivityForm);
const mockActivityTable = vi.mocked(ActivityTable);
const mockUseQuery = vi.mocked(useQuery);
const mockUseRecalculatePortfolioMutation = vi.mocked(useRecalculatePortfolioMutation);

describe("AccountPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    Object.assign(spendingSettings, { isEnabled: false, isLoading: false, accountIds: [] });

    mockUseSettingsContext.mockReturnValue({
      settings: createSettings(),
    } as unknown as ReturnType<typeof useSettingsContext>);

    mockUseAccounts.mockReturnValue({
      accounts: [createAccount()],
      isLoading: false,
    } as unknown as ReturnType<typeof useAccounts>);

    mockUseIsMobileViewport.mockReturnValue(false);

    mockUseRecalculatePortfolioMutation.mockReturnValue({
      mutate: vi.fn(),
    } as unknown as ReturnType<typeof useRecalculatePortfolioMutation>);

    mockUseCalculatePerformanceHistory.mockReturnValue({
      data: [createPerformanceResult()],
      isLoading: false,
      hasErrors: false,
      errorMessages: [],
    } as unknown as ReturnType<typeof useCalculatePerformanceHistory>);

    mockUseQuery.mockImplementation((options: unknown) => {
      const queryKey = (options as { queryKey?: unknown[] })?.queryKey;
      if (Array.isArray(queryKey) && queryKey[0] === "holdings") {
        return {
          data: { holdings: [createCashHolding()], incompleteAccounts: [] },
          isLoading: false,
          error: null,
        } as ReturnType<typeof useQuery>;
      }

      return {
        data: [],
        isLoading: false,
        error: null,
      } as ReturnType<typeof useQuery>;
    });

    vi.mocked(getHoldingsList).mockResolvedValue({
      holdings: [createCashHolding()],
      incompleteAccounts: [],
    });
  });

  it("displays live current account valuation instead of stale historical valuation", () => {
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [createHistoricalValuation({ totalValue: 100 })],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: createCurrentSummary({ totalValueBase: 125 }),
        accounts: [createCurrentAccountValuation({ totalValue: 125 })],
      },
      isLoading: false,
      isFetching: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);

    render(<AccountPage />);

    expect(screen.getByText("value:USD:125")).toBeInTheDocument();
    expect(screen.queryByText("value:USD:100")).not.toBeInTheDocument();
  });

  it("never displays a cached gain in another currency during recalculation", () => {
    mockAccountPage([createAccount()]);
    mockUseCalculatePerformanceHistory.mockReturnValue({
      data: [
        {
          ...createPerformanceResult(),
          scope: { id: "account-1", currency: "EUR" },
          summary: { amount: 42, amountStatus: "complete" },
        },
      ],
      isRecalculating: true,
    } as unknown as ReturnType<typeof useCalculatePerformanceHistory>);
    render(<AccountPage />);
    expect(screen.queryByText("gain-amount:42")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "All time" }));
    expect(screen.queryByText("gain-amount:42")).not.toBeInTheDocument();
  });

  it.each([
    ["ACCOUNT_PERFORMANCE_PENDING", "USD", true],
    ["ACCOUNT_PERFORMANCE_PENDING", "EUR", false],
    ["internal_error", "USD", false],
  ] as const)("filters cached lifetime summaries on %s in %s", (code, currency, keep) => {
    mockAccountPage([createAccount()]);
    const data = { ...createPerformanceResult(), scope: { id: "account-1", currency } };
    const original = mockUseQuery.getMockImplementation()!;
    mockUseQuery.mockImplementation((options) =>
      options.queryKey[0] === QueryKeys.PERFORMANCE_SUMMARY
        ? ({ data, error: new BackendError(code) } as unknown as ReturnType<typeof useQuery>)
        : original(options),
    );
    render(<AccountPage />);
    const metrics = vi.mocked(AccountMetrics).mock.calls.at(-1)![0];
    expect(metrics.allTimePerformance).toBe(keep ? data : null);
    expect(metrics.isRecalculating).toBe(code === "ACCOUNT_PERFORMANCE_PENDING");
  });

  it.each([
    [-0.00001, false],
    [-50, true],
  ])("asks to review cash impact for a %s USD cash balance: %s", (cashBalance, warns) => {
    mockAccountPage([createAccount()]);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [createHistoricalValuation({ cashBalance })],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    render(<AccountPage />);
    const metrics = vi.mocked(AccountMetrics).mock.calls.at(-1)![0];
    expect(metrics.balanceWarning !== undefined).toBe(warns);
  });

  it("loads a separate lifetime summary only for a bounded transaction account", () => {
    mockAccountPage([createAccount()]);
    const summaryEnabled = () =>
      mockUseQuery.mock.calls
        .map(([query]) => query)
        .filter((query) => query.queryKey[0] === QueryKeys.PERFORMANCE_SUMMARY)
        .at(-1)?.enabled;
    const { unmount } = render(<AccountPage />);
    expect(summaryEnabled()).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "All time" }));
    expect(summaryEnabled()).toBe(false);
    unmount();

    mockAccountPage([{ ...createAccount(), trackingMode: "HOLDINGS" }]);
    render(<AccountPage />);
    expect(summaryEnabled()).toBe(false);
  });

  it.each(["USD", "CAD"])(
    "keeps USD gain in a %s portfolio when switching to ALL after a share transfer",
    (currency) => {
      mockUseSettingsContext.mockReturnValue({
        settings: { ...createSettings(), baseCurrency: currency },
      } as ReturnType<typeof useSettingsContext>);
      const fxRateToBase = currency === "USD" ? 1 : 1.25;
      const totalValueBase = 1320 * fxRateToBase;
      const gain = 60;
      mockUseValuationHistory.mockReturnValue({
        valuationHistory: [
          createHistoricalValuation({
            totalValue: 1320,
            netContribution: 1000,
            baseCurrency: currency,
            fxRateToBase,
            totalValueBase,
          }),
        ],
        isLoading: false,
      } as ReturnType<typeof useValuationHistory>);
      mockUseCurrentValuation.mockReturnValue({
        isLoading: false,
        isFetching: false,
        error: null,
        currentValuation: {
          summary: { ...createCurrentSummary({ totalValueBase }), baseCurrency: currency },
          accounts: [
            createCurrentAccountValuation({
              totalValue: 1320,
              baseCurrency: currency,
              fxRateToBase,
              totalValueBase,
            }),
          ],
        },
      } as ReturnType<typeof useCurrentValuation>);
      mockUseCalculatePerformanceHistory.mockReturnValue({
        data: [
          {
            ...createPerformanceResult(),
            scope: { id: "account-1", currency: "USD" },
            summary: {
              amount: gain,
              amountStatus: "complete",
              basis: "marketValue",
              quality: "ok",
              basisStatus: "complete",
              reasons: [],
            },
            returns: { twr: { period: 60 / 1260 }, moneyWeighted: {}, returnOnCost: {} },
          },
        ],
      } as unknown as ReturnType<typeof useCalculatePerformanceHistory>);

      render(<AccountPage />);
      expect(screen.getByText(`gain-amount:${gain}`)).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "All time" }));
      expect(screen.getByText(`return-percent:${60 / 1260}`)).toBeInTheDocument();
      expect(screen.getByText(`gain-amount:${gain}`)).toHaveAttribute("data-currency", "USD");
      expect(mockUseCalculatePerformanceHistory).toHaveBeenLastCalledWith(
        expect.objectContaining({ reportingCurrency: "account" }),
      );
    },
  );

  it.each(["complete", "unavailable", "partialUnpriced"] as const)(
    "uses account-currency completeness for ALL returns (%s)",
    (accountValueStatus) => {
      mockUseValuationHistory.mockReturnValue({
        valuationHistory: [createHistoricalValuation({ totalValue: 100, netContribution: 100 })],
        isLoading: false,
        error: null,
      } as unknown as ReturnType<typeof useValuationHistory>);
      mockUseCurrentValuation.mockReturnValue({
        currentValuation: {
          summary: createCurrentSummary({ totalValueBase: 0 }),
          accounts: [
            createCurrentAccountValuation({
              totalValue: 125,
              totalValueBase: 0,
              accountValueStatus,
              valueStatus: "unavailable",
            }),
          ],
        },
        isLoading: false,
        isFetching: false,
        error: null,
      } as unknown as ReturnType<typeof useCurrentValuation>);
      mockUseCalculatePerformanceHistory.mockReturnValue({
        data: [
          {
            ...createPerformanceResult(),
            summary: {
              amount: 60,
              amountStatus: "complete",
              basis: "marketValue",
              basisStatus: "complete",
              quality: "ok",
              reasons: [],
            },
            returns: { twr: { period: 0.25 }, moneyWeighted: { period: 0.25 }, returnOnCost: {} },
          },
        ],
        isLoading: false,
        hasErrors: false,
        errorMessages: [],
      } as unknown as ReturnType<typeof useCalculatePerformanceHistory>);
      render(<AccountPage />);
      fireEvent.click(screen.getByRole("button", { name: "All time" }));
      expect(Boolean(screen.queryByText("gain-amount:60"))).toBe(accountValueStatus === "complete");
      const accountReturn = screen.getByText(
        accountValueStatus === "complete" ? "return-percent:0.25" : "return-percent:none",
      );
      // The return opens its own popover: it is not part of the value's update
      // card, which opens on hover.
      expect(screen.getByTestId("account-update-trigger").contains(accountReturn)).toBe(false);
    },
  );

  it("does not use stale historical timestamp when live current valuation has no source data", () => {
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [
        createHistoricalValuation({
          totalValue: 100,
          calculatedAt: "2026-03-17T10:00:00Z",
        }),
      ],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: createCurrentSummary({ sourceDataAsOf: null }),
        accounts: [createCurrentAccountValuation({ sourceDataAsOf: null, totalValue: 0 })],
      },
      isLoading: false,
      isFetching: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);

    render(<AccountPage />);

    expect(screen.getByTestId("account-as-of")).toHaveTextContent("");
  });

  it("uses account-level current valuation notices in the account header", () => {
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [createHistoricalValuation({ totalValue: 100 })],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: {
          ...createCurrentSummary({ totalValueBase: 125 }),
          warnings: ["Summary notice"],
        },
        accounts: [
          createCurrentAccountValuation({
            totalValue: 125,
            warnings: ["Some exchange rates are missing, so this value may be approximate."],
          }),
        ],
      },
      isLoading: false,
      isFetching: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);

    render(<AccountPage />);

    expect(screen.getByTestId("account-notices")).toHaveTextContent(
      "Some exchange rates are missing, so this value may be approximate.",
    );
    expect(screen.getByTestId("account-notices")).not.toHaveTextContent("Summary notice");
  });

  it("adds an activities tab to the account detail area", () => {
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [createHistoricalValuation({ totalValue: 100 })],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: createCurrentSummary({ totalValueBase: 125 }),
        accounts: [createCurrentAccountValuation({ totalValue: 125 })],
      },
      isLoading: false,
      isFetching: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);

    render(<AccountPage />);

    expect(screen.getByText("Activities")).toBeInTheDocument();
    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      mode: "infinite",
      filters: { accountIds: [] },
    });

    fireEvent.click(screen.getByRole("button", { name: "Activities" }));

    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      mode: "infinite",
      filters: { accountIds: ["account-1"] },
    });
    expect(screen.getByRole("link", { name: /Explore/i })).toHaveAttribute(
      "href",
      "/activities?account=account-1",
    );
  });

  it("scopes activities to a hidden account opened by URL", () => {
    mockAccountPage([{ ...createAccount(), isActive: false }]);

    render(<AccountPage />);

    expect(screen.getAllByText("Brokerage").length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("button", { name: "Activities" }));

    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      mode: "infinite",
      filters: { accountIds: ["account-1"] },
    });
  });

  it.each([AccountType.CASH, AccountType.CREDIT_CARD])(
    "asks for running balances on a %s account's activities",
    (accountType) => {
      mockAccountPage([{ ...createAccount(), accountType, name: "Checking" }]);

      render(<AccountPage />);

      expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
        filters: { accountIds: ["account-1"] },
        includeCashBalances: true,
      });
    },
  );

  describe("for an account in Spending", () => {
    const mockSpendingAccount = (accountType: AccountType = AccountType.CASH) =>
      mockAccountPage([{ ...createAccount(), accountType, name: "Checking" }]);
    const lastSearch = () => mockUseActivitySearch.mock.calls.at(-1)?.[0];
    /** How many of the account's activities Spending has no row for. */
    const mockOutsideSpending = (result: { data?: number; isLoading?: boolean }) => {
      const others = mockUseQuery.getMockImplementation()!;
      mockUseQuery.mockImplementation((options, ...rest) =>
        options.queryKey[1] === "outsideSpending"
          ? ({ isLoading: false, ...result } as ReturnType<typeof useQuery>)
          : others(options, ...rest),
      );
    };

    it.each([AccountType.CASH, AccountType.CREDIT_CARD])(
      "shows a %s account's activities as Spending does, without the page's own search",
      (accountType) => {
        Object.assign(spendingSettings, { isEnabled: true, accountIds: ["account-1"] });
        mockSpendingAccount(accountType);
        mockOutsideSpending({ data: 0 });
        render(<AccountPage />);

        expect(screen.getByTestId("spending-list")).toHaveAttribute("data-account", "account-1");
        expect(screen.getAllByRole("link", { name: /Explore/i })).toHaveLength(1);
        expect(lastSearch()).toMatchObject({ filters: { accountIds: [] } });
        expect(mockActivityTable).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Record Transaction" }));
        expect(openAddForm).toHaveBeenCalledOnce();
        expect(navigate).not.toHaveBeenCalled();
      },
    );

    // A broker's cash account that sends its balance opens on its snapshots.
    it("still records a transaction while the Spending list is not open", () => {
      Object.assign(spendingSettings, { isEnabled: true, accountIds: ["account-1"] });
      mockAccountPage([
        {
          ...createAccount(),
          accountType: AccountType.CASH,
          trackingMode: "HOLDINGS",
          providerAccountId: "broker-1",
        },
      ]);
      mockOutsideSpending({ data: 0 });
      render(<AccountPage />);

      expect(screen.queryByTestId("spending-list")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Record Transaction" }));
      expect(navigate).toHaveBeenCalledWith("/activities/manage?account=account-1");
    });

    it.each([AccountType.CASH, AccountType.CREDIT_CARD])(
      "opens a %s account with what is owed only when it is a card",
      (accountType) => {
        mockSpendingAccount(accountType);
        const others = mockUseQuery.getMockImplementation()!;
        // Neither is an investment account, so neither lists holdings.
        mockUseQuery.mockImplementation((options, ...rest) =>
          options.queryKey[0] === QueryKeys.HOLDINGS
            ? ({ data: { holdings: [], incompleteAccounts: [] } } as unknown as ReturnType<
                typeof useQuery
              >)
            : others(options, ...rest),
        );
        render(<AccountPage />);
        expect(Boolean(screen.queryByTestId("credit-card-overview"))).toBe(
          accountType === AccountType.CREDIT_CARD,
        );
      },
    );

    it.each([
      ["Spending is off", { isEnabled: false, accountIds: ["account-1"] }],
      ["the account isn't in Spending", { isEnabled: true, accountIds: ["other"] }],
    ])("keeps the activity table when %s", (_, settings) => {
      Object.assign(spendingSettings, settings);
      mockSpendingAccount();
      render(<AccountPage />);

      expect(screen.queryByTestId("spending-list")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Record Transaction" }));
      expect(openAddForm).not.toHaveBeenCalled();
      expect(navigate).toHaveBeenCalledWith("/activities/manage?account=account-1");
      expect(lastSearch()).toMatchObject({ filters: { accountIds: ["account-1"] } });
      expect(mockActivityTable).toHaveBeenCalled();
    });

    it("tells the activity table the account's type, which signs a card's interest", () => {
      mockSpendingAccount(AccountType.CREDIT_CARD);
      render(<AccountPage />);
      const { accountTypeById } = mockActivityTable.mock.lastCall![0];
      expect(accountTypeById?.get("account-1")).toBe("CREDIT_CARD");
    });

    it.each([
      ["has activities Spending doesn't list", { data: 1 }],
      ["can't tell whether it has any", { data: undefined }],
    ])("keeps the activity table when the account %s", (_, result) => {
      Object.assign(spendingSettings, { isEnabled: true, accountIds: ["account-1"] });
      mockSpendingAccount();
      mockOutsideSpending(result);
      render(<AccountPage />);

      expect(screen.queryByTestId("spending-list")).not.toBeInTheDocument();
      expect(lastSearch()).toMatchObject({ filters: { accountIds: ["account-1"] } });
      expect(mockActivityTable).toHaveBeenCalled();
    });

    it.each([
      [AccountType.CASH, ["BUY", "SELL", "SPLIT", "DIVIDEND", "ADJUSTMENT", "UNKNOWN"]],
      [
        AccountType.CREDIT_CARD,
        ["BUY", "SELL", "SPLIT", "DIVIDEND", "DEPOSIT", "TAX", "ADJUSTMENT", "UNKNOWN"],
      ],
    ])("counts what Spending doesn't list on a %s account", async (accountType, activityTypes) => {
      Object.assign(spendingSettings, { isEnabled: true, accountIds: ["account-1"] });
      mockSpendingAccount(accountType);
      render(<AccountPage />);
      vi.mocked(searchActivities).mockResolvedValue({ data: [], meta: { totalRowCount: 3 } });

      const query = mockUseQuery.mock.calls
        .map(([options]) => options)
        .find((options) => options.queryKey[1] === "outsideSpending");

      expect(query?.enabled).toBe(true);
      await expect((query?.queryFn as () => Promise<number>)()).resolves.toBe(3);
      expect(searchActivities).toHaveBeenLastCalledWith(
        0,
        1,
        { accountIds: ["account-1"], activityTypes },
        "",
      );
    });

    it("keeps the activity table on an investment account", () => {
      Object.assign(spendingSettings, { isEnabled: true, accountIds: ["account-1"] });
      mockAccountPage([createAccount()]);
      render(<AccountPage />);
      fireEvent.click(screen.getByRole("button", { name: "Activities" }));

      expect(screen.queryByTestId("spending-list")).not.toBeInTheDocument();
      expect(mockActivityTable).toHaveBeenCalled();
    });

    it.each([
      ["the Spending settings load", { isLoading: true }, {}],
      [
        "it knows Spending lists everything",
        { isEnabled: true, accountIds: ["account-1"] },
        { isLoading: true },
      ],
    ])("shows neither list until %s", (_, settings, result) => {
      Object.assign(spendingSettings, settings);
      mockSpendingAccount();
      mockOutsideSpending(result);
      render(<AccountPage />);

      expect(screen.queryByTestId("spending-list")).not.toBeInTheDocument();
      expect(mockActivityTable).not.toHaveBeenCalled();
      expect(lastSearch()).toMatchObject({ filters: { accountIds: [] } });
    });
  });

  it("asks for end-of-day cash on an investment account while its list runs in date order", () => {
    mockAccountPage([createAccount()]);
    render(<AccountPage />);
    fireEvent.click(screen.getByRole("button", { name: "Activities" }));

    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      filters: { accountIds: ["account-1"] },
      includeCashBalances: true,
    });
    expect(mockActivityTable.mock.calls.at(-1)?.[0]).toMatchObject({ groupByDay: true });

    // Sorted by another column, the list is flat and has no cash to show.
    act(() => {
      mockActivityTable.mock.calls
        .at(-1)?.[0]
        .onSortingChange([{ id: "activityType", desc: false }]);
    });

    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      includeCashBalances: false,
    });
    expect(mockActivityTable.mock.calls.at(-1)?.[0]).toMatchObject({ groupByDay: false });
  });

  it("does not ask for balances on a holdings-mode account", () => {
    mockAccountPage([
      { ...createAccount(), accountType: AccountType.CASH, trackingMode: "HOLDINGS" },
    ]);
    render(<AccountPage />);

    expect(mockUseActivitySearch.mock.calls.at(-1)?.[0]).toMatchObject({
      includeCashBalances: false,
    });
  });

  it("offers a hidden account in its own activity form and switcher", () => {
    mockAccountPage([
      { ...createAccount(), isActive: false },
      { ...createAccount(), id: "account-2", name: "Savings" },
      { ...createAccount(), id: "account-3", name: "Old Broker", isActive: false },
    ]);

    render(<AccountPage />);

    const formProps = mockActivityForm.mock.calls.at(-1)?.[0];
    const allAccountIds = ["account-1", "account-2", "account-3"];
    expect(formProps?.accounts.map((option) => option.value)).toEqual(allAccountIds);
    expect(formProps?.transferAccounts?.map((option) => option.value)).toEqual(allAccountIds);

    expect(screen.getByText("Brokerage (USD)")).toBeInTheDocument();
    expect(screen.getByText("Savings (USD)")).toBeInTheDocument();
    expect(screen.queryByText("Old Broker (USD)")).not.toBeInTheDocument();
  });

  it.each(["TRANSACTIONS", "HOLDINGS"] as const)(
    "edits the account from the menu in %s mode",
    (trackingMode) => {
      mockAccountPage([{ ...createAccount(), trackingMode }]);
      render(<AccountPage />);

      fireEvent.click(screen.getByRole("button", { name: /Edit Account|edit_account/ }));
      fireEvent.click(screen.getByText("editing:account-1"));
      expect(screen.queryByText("editing:account-1")).not.toBeInTheDocument();
    },
  );

  it("hides the account from the menu, keeping its stored settings", () => {
    updateAccount.mockClear();
    mockAccountPage([{ ...createAccount(), meta: '{"includeIn":{"netWorth":false}}' }]);
    render(<AccountPage />);

    fireEvent.click(screen.getByRole("button", { name: /^Hide$|operations_hide/ }));
    expect(updateAccount).toHaveBeenCalledWith(
      expect.objectContaining({ id: "account-1", isActive: false, meta: undefined }),
    );
    expect(navigate).not.toHaveBeenCalled();
  });

  it("archives from the menu after asking, then goes back", () => {
    updateAccount.mockClear();
    mockAccountPage([createAccount()]);
    render(<AccountPage />);

    fireEvent.click(screen.getByRole("button", { name: /^Archive$|operations_archive/ }));
    expect(updateAccount).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText("confirm-archive"));
    const [sent, options] = updateAccount.mock.calls[0] as [Account, { onSuccess: () => void }];
    expect(sent).toMatchObject({ id: "account-1", isArchived: true, meta: undefined });
    expect(navigate).not.toHaveBeenCalled();
    options.onSuccess();
    expect(navigate).toHaveBeenCalledWith(-1);
  });

  it("loads activity markers for a hidden account", () => {
    mockAccountPage([{ ...createAccount(), isActive: false }]);

    render(<AccountPage />);

    // The marker toggle is the icon button its tooltip text sits beside.
    fireEvent.click(screen.getByText("Show snapshot markers").previousElementSibling!);

    const markerQuery = mockUseQuery.mock.calls
      .map(([options]) => options as { queryKey: unknown[]; enabled?: boolean })
      .filter((options) => options.queryKey[1] === "markerTypes")
      .at(-1);
    expect(markerQuery?.enabled).toBe(true);
  });

  it("marks an activity on its day in the configured time zone", async () => {
    mockAccountPage([createAccount()]);
    // 03:00 UTC on Dec 1 is still Nov 30 in Chicago, the settings' zone.
    vi.mocked(searchActivities).mockResolvedValue({
      data: [createActivity("2026-12-01T03:00:00+00:00")],
      meta: { totalRowCount: 1 },
    });

    render(<AccountPage />);

    const markerQuery = mockUseQuery.mock.calls
      .map(
        ([options]) =>
          options as { queryKey: unknown[]; queryFn: () => Promise<Map<string, Set<string>>> },
      )
      .filter((options) => options.queryKey[1] === "markerTypes")
      .at(-1);
    const markers = await markerQuery?.queryFn();
    expect([...(markers?.keys() ?? [])]).toEqual(["2026-11-30"]);
  });

  it("defaults to the snapshots tab for holdings-mode accounts without a holdings tab", () => {
    mockUseAccounts.mockReturnValue({
      accounts: [{ ...createAccount(), trackingMode: "HOLDINGS" }],
      isLoading: false,
    } as unknown as ReturnType<typeof useAccounts>);
    mockUseValuationHistory.mockReturnValue({
      valuationHistory: [createHistoricalValuation({ totalValue: 100 })],
      isLoading: false,
      error: null,
    } as unknown as ReturnType<typeof useValuationHistory>);
    mockUseCurrentValuation.mockReturnValue({
      currentValuation: {
        summary: createCurrentSummary({ totalValueBase: 125 }),
        accounts: [createCurrentAccountValuation({ totalValue: 125 })],
      },
      isLoading: false,
      isFetching: false,
      error: null,
    } as unknown as ReturnType<typeof useCurrentValuation>);

    render(<AccountPage />);

    expect(screen.getByText("snapshot-history")).toBeInTheDocument();
  });
  it("uses the configured calendar day for the initial account range", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-31T16:30:00Z"));
      mockUseSettingsContext.mockReturnValue({
        settings: { baseCurrency: "USD", timezone: "Asia/Shanghai" },
      } as ReturnType<typeof useSettingsContext>);
      render(<AccountPage />);
      expect(mockUseValuationHistory.mock.calls[0][0]).toEqual({
        from: new Date(2026, 9, 1),
        to: new Date(2027, 0, 1),
      });
    } finally {
      vi.useRealTimers();
    }
  });
});

// Mocks `useAccounts` like the real hook, which drops hidden accounts unless
// `filterActive: false`, and gives the page a valuation to render.
function mockAccountPage(accounts: Account[]) {
  mockUseAccounts.mockImplementation(
    (options) =>
      ({
        accounts:
          options?.filterActive === false ? accounts : accounts.filter((acc) => acc.isActive),
        isLoading: false,
      }) as unknown as ReturnType<typeof useAccounts>,
  );
  mockUseValuationHistory.mockReturnValue({
    valuationHistory: [createHistoricalValuation({ totalValue: 100 })],
    isLoading: false,
    error: null,
  } as unknown as ReturnType<typeof useValuationHistory>);
  mockUseCurrentValuation.mockReturnValue({
    currentValuation: {
      summary: createCurrentSummary({ totalValueBase: 125 }),
      accounts: [createCurrentAccountValuation({ totalValue: 125 })],
    },
    isLoading: false,
    isFetching: false,
    error: null,
  } as unknown as ReturnType<typeof useCurrentValuation>);
}

function createSettings(): Settings {
  return {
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
}

function createAccount(): Account {
  return {
    id: "account-1",
    name: "Brokerage",
    accountType: AccountType.SECURITIES,
    group: "Investments",
    currency: "USD",
    isDefault: false,
    isActive: true,
    isArchived: false,
    trackingMode: "TRANSACTIONS",
    createdAt: new Date("2026-01-01T00:00:00Z"),
    updatedAt: new Date("2026-01-01T00:00:00Z"),
  };
}

function createActivity(date: string): ActivityDetails {
  return {
    id: "activity-1",
    activityType: ActivityType.DEPOSIT,
    date,
    quantity: "0",
    unitPrice: "0",
    amount: "100",
    fee: "0",
    currency: "USD",
    needsReview: false,
    createdAt: date,
    assetId: "",
    updatedAt: date,
    accountId: "account-1",
    accountName: "Brokerage",
    accountCurrency: "USD",
    assetSymbol: "",
  };
}

function createCashHolding(): Holding {
  return {
    id: "USD",
    accountId: "account-1",
    holdingType: "cash",
    quantity: 1,
    marketValue: { local: 1, base: 1 },
  } as Holding;
}

function createHistoricalValuation(overrides: Partial<AccountValuation> = {}): AccountValuation {
  const id = overrides.id ?? "valuation-1";
  return {
    accountId: "account-1",
    valuationDate: "2026-03-17",
    accountCurrency: "USD",
    baseCurrency: "USD",
    fxRateToBase: 1,
    cashBalance: 0,
    investmentMarketValue: overrides.totalValue ?? 100,
    totalValue: overrides.totalValue ?? 100,
    costBasis: 0,
    bookBasis: 0,
    netContribution: 0,
    cashBalanceBase: 0,
    investmentMarketValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 100,
    totalValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 100,
    costBasisBase: 0,
    bookBasisBase: 0,
    netContributionBase: 0,
    externalInflowBase: 0,
    externalOutflowBase: 0,
    externalFlowSource: "UNKNOWN",
    performanceEligibleValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 100,
    valueStatus: "complete",
    basisStatus: "complete",
    calculatedAt: overrides.calculatedAt ?? "2026-03-17T10:00:00Z",
    ...overrides,
    id,
  };
}

function createCurrentAccountValuation(
  overrides: Partial<CurrentAccountValuation> = {},
): CurrentAccountValuation {
  return {
    accountId: "account-1",
    accountCurrency: "USD",
    baseCurrency: "USD",
    fxRateToBase: 1,
    cashBalance: 0,
    investmentMarketValue: overrides.totalValue ?? 125,
    totalValue: overrides.totalValue ?? 125,
    cashBalanceBase: 0,
    investmentMarketValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 125,
    totalValueBase: overrides.totalValueBase ?? overrides.totalValue ?? 125,
    sourceDataAsOf: overrides.sourceDataAsOf ?? "2026-03-17T12:00:00Z",
    calculatedAt: "2026-03-17T12:05:00Z",
    warnings: [],
    ...overrides,
  };
}

function createCurrentSummary(overrides: {
  totalValueBase?: number;
  sourceDataAsOf?: string | null;
}) {
  const totalValueBase = overrides.totalValueBase ?? 125;
  return {
    scopeId: "account:account-1",
    baseCurrency: "USD",
    cashBalanceBase: 0,
    investmentMarketValueBase: totalValueBase,
    totalValueBase,
    holdingsCount: 1,
    accountCount: 1,
    currencySplit: [],
    cashCurrencySplit: [],
    sourceDataAsOf: overrides.sourceDataAsOf ?? "2026-03-17T12:00:00Z",
    calculatedAt: "2026-03-17T12:05:00Z",
    warnings: [],
  };
}

function createPerformanceResult(): PerformanceResult {
  return {
    scope: { id: "account-1", currency: "USD" },
    returns: { twr: {}, moneyWeighted: {}, returnOnCost: {} },
    attribution: {
      contributions: 0,
      distributions: 0,
      income: 0,
      realizedPnl: 0,
      unrealizedPnlChange: 0,
      fxEffect: 0,
      fees: 0,
      taxes: 0,
      residual: 0,
    },
    risk: {},
    dataQuality: { status: "ok", warnings: [] },
    period: { startDate: null, endDate: null },
  };
}
