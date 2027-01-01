import { createInstance, type TFunction } from "i18next";
import type { ListDisplayOption } from "@/components/view-menu";
import zhCommon from "@/i18n/locales/zh/common.json";
import zhCommonTaxonomies from "@/i18n/locales/zh/taxonomies.json";
import type { TaxonomyCategory } from "@/lib/types";
import type { FilterOption } from "./transactions-filter-bar";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@/test/render";
import { ActivityStatus, ActivityType } from "@/lib/constants";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActivityUpdate } from "@/lib/types";
import {
  ActivityEditCancelled,
  ActivitySplitReviewProvider,
} from "./activity-split-review-provider";
import type { TransactionRowVM } from "../lib/transactions-helpers";
import { SpendingTransactionsTab } from "./spending-transactions-tab";
import { profilePreferenceKey } from "@/hooks/use-persistent-state";
import { ACTIVITY_DATE_RANGE_KEY } from "@/pages/activity/utils/date-range-filter";
import type { DateRange } from "react-day-picker";
import { useCashActivityPage } from "../hooks/use-cash-activity-search";
import { resolveDatePeriodPreset } from "../lib/date-period-presets";

const USD_ACCOUNT = "acct-usd";
const EUR_ACCOUNT = "acct-eur";

const mocks = vi.hoisted(() => {
  const accounts = [
    {
      id: "acct-usd",
      name: "Revolut (USD)",
      accountType: "CASH",
      currency: "USD",
      isDefault: false,
      isActive: true,
      isArchived: false,
      createdAt: "2026-01-01T00:00:00.000Z",
      updatedAt: "2026-01-01T00:00:00.000Z",
    },
    {
      id: "acct-eur",
      name: "Revolut (EUR)",
      accountType: "CASH",
      currency: "EUR",
      isDefault: false,
      isActive: true,
      isArchived: false,
      createdAt: "2026-01-01T00:00:00.000Z",
      updatedAt: "2026-01-01T00:00:00.000Z",
    },
  ];

  const transferOut = {
    id: "out-1",
    accountId: "acct-usd",
    activityType: "TRANSFER_OUT",
    status: "POSTED",
    activityDate: "2026-09-17T11:06:00.000Z",
    amount: "1000",
    currency: "USD",
    notes: "-> Revolut (EUR)",
    sourceGroupId: "group-1",
    metadata: { flow: { is_external: false } },
    isUserModified: false,
    needsReview: false,
    createdAt: "2026-09-17T11:06:00.000Z",
    updatedAt: "2026-09-17T11:06:00.000Z",
    cashFlowBucket: "neutral",
    assignments: [],
    splits: [],
    netAmount: -1000,
  };

  const mutation = {
    mutate: vi.fn(),
    mutateAsync: vi.fn(),
    isPending: false,
    error: null,
    isError: false,
  };

  return {
    timezone: undefined as string | undefined,
    categories: [] as TaxonomyCategory[],
    moreItems: [] as Record<string, unknown>[],
    seeRequest: vi.fn<(request: { payeeIds?: string[]; cashFlowBuckets?: string[] }) => object>(
      () => ({}),
    ),
    /** The page's query string. */
    setPayees: vi.fn(),
    offerCategory: vi.fn(),
    offerPayee: vi.fn(),
    resumePayees: vi.fn(),
    restoreCleared: vi.fn(),
    bulkProps: undefined as
      | undefined
      | {
          selectedCount: number;
          onApprove?: () => void;
          onSetPayee: (payee: { id: string } | null) => Promise<void>;
          onResumePayee?: () => Promise<void>;
        },
    translate: undefined as TFunction | undefined,
    filterProps: undefined as
      | {
          categoryOptions: FilterOption[];
          subcategoryOptions: FilterOption[];
          payeeOptions: FilterOption[];
          baseCurrency: string;
          onPayeesChange: (next: Set<string>) => void;
          selectedFlows: Set<string>;
          filtersActive: boolean;
          onClearAll: () => void;
          endControl?: React.ReactNode;
          singleAccount?: boolean;
          onStatusFilterChange: (next: "all" | "needs_review") => void;
          displayOptions: ListDisplayOption[];
          selectedNet: { byCurrency: unknown[] };
          dateRange: DateRange | undefined;
          onDateRangeChange: (next: DateRange | undefined) => void;
        }
      | undefined,
    compactViewport: false,
    searchParams: new URLSearchParams(),
    setSearchParams: vi.fn(),
    gridProps: undefined as
      | undefined
      | { pageIndex: number; onPageChange: (index: number) => void },
    accounts,
    transferOut,
    mutation,
    getTransferPairForActivity: vi.fn(),
    invalidateQueries: vi.fn(),
    createActivity: vi.fn(),
    updateActivity: vi.fn(),
    reviewActivitiesSplitEffects: vi.fn(),
    toastError: vi.fn(),
    toastSuccess: vi.fn(),
    saveActivities: vi.fn(),
    useMutation: vi.fn(),
    formProps: vi.fn(),
  };
});

vi.mock("@/adapters", () => ({
  createActivity: mocks.createActivity,
  saveActivities: mocks.saveActivities,
  deleteActivity: vi.fn(),
  updateActivity: mocks.updateActivity,
  reviewActivitiesSplitEffects: mocks.reviewActivitiesSplitEffects,
  logger: { error: vi.fn(), warn: vi.fn(), info: vi.fn() },
  getTransferPairForActivity: mocks.getTransferPairForActivity,
}));

vi.mock("sonner", () => ({ toast: { error: mocks.toastError, success: mocks.toastSuccess } }));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => mocks.translate?.(key) ?? key,
    i18n: { language: "en" },
  }),
}));

vi.mock("react-router-dom", () => ({
  Link: ({ to, children }: { to: string; children?: React.ReactNode }) => (
    <a href={to}>{children}</a>
  ),
  useSearchParams: () => [mocks.searchParams, mocks.setSearchParams],
}));

vi.mock("@tanstack/react-query", () => ({
  useQueryClient: () => ({ invalidateQueries: mocks.invalidateQueries }),
  useMutation: mocks.useMutation,
}));

vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: (opts: { count: number }) => ({
    getVirtualItems: () =>
      Array.from({ length: opts.count }, (_, index) => ({
        index,
        key: `virtual-${index}`,
        start: index * 45,
        end: index * 45 + 45,
      })),
    getTotalSize: () => opts.count * 45,
    measureElement: () => undefined,
    scrollMargin: 0,
  }),
}));

vi.mock("@/hooks/use-accounts", () => ({
  useAccounts: () => ({ accounts: mocks.accounts, isLoading: false }),
}));
vi.mock("@/hooks/use-platform", () => ({
  useIsMobileViewport: () => false,
  useIsCompactTableViewport: () => mocks.compactViewport,
}));
vi.mock("@/hooks/use-virtual-scroll-container", () => ({
  observeCurrentScrollOffset: vi.fn(),
  useVirtualScrollContainer: () => ({
    listRef: { current: null },
    scrollElement: null,
    scrollMargin: 0,
  }),
}));
vi.mock("@/hooks/use-debounced-value", () => ({ useDebouncedValue: (value: unknown) => value }));
vi.mock("@/hooks/use-taxonomies", () => ({
  useTaxonomy: () => ({ data: { categories: mocks.categories } }),
}));
vi.mock("@/lib/settings-provider", () => ({
  useSettingsContext: () => ({ settings: { timezone: mocks.timezone, baseCurrency: "CZK" } }),
}));

vi.mock("../hooks/use-cash-activity-search", () => ({
  useCashActivityPage: vi.fn(() => ({
    items: [mocks.transferOut],
    totalCount: 1,
    pageCount: 1,
    net: null,
    baseCurrency: "EUR",
    isLoading: false,
    isFetching: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  })),
  useCashActivitySearch: (request: { payeeIds?: string[]; cashFlowBuckets?: string[] }) => ({
    ...mocks.seeRequest(request),
    items: [mocks.transferOut, ...mocks.moreItems],
    totalCount: 1,
    net: [],
    baseCurrency: "EUR",
    isLoading: false,
    isFetching: false,
    isFetchingNextPage: false,
    isFetchNextPageError: false,
    isError: false,
    error: null,
    hasNextPage: false,
    fetchNextPage: vi.fn(),
    refetch: vi.fn(),
  }),
}));

vi.mock("../hooks/use-cash-activities", () => ({
  useAssignActivityCategory: () => mocks.mutation,
  useBulkAssignCategories: () => mocks.mutation,
  useUnassignActivityCategory: () => mocks.mutation,
  useReplaceActivitySplits: () => mocks.mutation,
  useClearActivitySplits: () => mocks.mutation,
  useSetActivityEvent: () => mocks.mutation,
}));
vi.mock("./transaction-follow-ups", () => ({
  useTransactionFollowUps: () => ({
    offerCategory: mocks.offerCategory,
    offerPayee: mocks.offerPayee,
    dialogs: null,
  }),
}));
vi.mock("../hooks/use-payees", () => ({
  usePayees: () => ({ data: [{ id: "p-1", name: "Cafe", mergedIds: [] }] }),
  useSetActivityPayees: () => ({ mutateAsync: mocks.setPayees }),
  useResumeActivityPayees: () => ({ mutateAsync: mocks.resumePayees }),
  useRestoreClearedPayees: () => ({ mutate: mocks.restoreCleared }),
}));
vi.mock("../hooks/use-spending-events", () => ({
  useSpendingEvents: () => ({ data: [] }),
  useEventTypes: () => ({ data: [] }),
}));
vi.mock("../hooks/use-spending-settings", () => ({
  useSpendingSettings: () => ({ accountIds: [USD_ACCOUNT, EUR_ACCOUNT] }),
}));

vi.mock("./cash-activity-form", () => ({
  CashActivityForm: (props: { activity?: { id: string }; open: boolean }) => {
    mocks.formProps(props);
    return props.open ? <div data-testid="cash-form">{props.activity?.id}</div> : null;
  },
}));
vi.mock("@/pages/activity/components/mobile-forms/mobile-activity-form", () => ({
  MobileActivityForm: () => null,
}));
vi.mock("@/pages/activity/components/transfer-match-dialog", () => ({
  TransferMatchDialog: () => null,
}));
vi.mock("@/pages/activity/components/activity-form", () => ({
  ActivityForm: ({ activity, open }: { activity?: unknown; open: boolean }) =>
    open ? <div data-testid="activity-form">{JSON.stringify(activity)}</div> : null,
}));
vi.mock("./delete-transactions-dialog", () => ({ DeleteTransactionsDialog: () => null }));
vi.mock("./transaction-card", () => ({ TransactionCard: () => null }));
vi.mock("./split-transaction-sheet", () => ({ SplitTransactionSheet: () => null }));
vi.mock("./transactions-bulk-bar", () => ({
  TransactionsBulkBar: (props: NonNullable<typeof mocks.bulkProps>) => {
    mocks.bulkProps = props;
    return <div data-testid="bulk-bar" />;
  },
  TransactionsPhoneBulkBar: () => null,
}));
vi.mock("./spending-activity-data-grid", () => ({
  SpendingActivityDataGrid: (props: NonNullable<typeof mocks.gridProps>) => {
    mocks.gridProps = props;
    return <div data-testid="spending-grid" />;
  },
}));
vi.mock("./transactions-filter-bar", () => ({
  TransactionsFilterBar: (props: NonNullable<typeof mocks.filterProps>) => {
    mocks.filterProps = props;
    return null;
  },
}));

vi.mock("./transaction-day-header", async () => {
  const React = await import("react");
  const Null = React.forwardRef((_props: unknown, _ref: unknown) => null);
  Null.displayName = "NullDayHeader";
  return { TransactionDayHeader: Null, TransactionDayHeading: Null };
});

vi.mock("./transaction-row", async () => {
  const React = await import("react");
  const TransactionRow = React.forwardRef(
    (
      props: {
        row: { activity: { id: string } };
        onEdit: (row: unknown) => void;
        onToggleSelect: (id: string) => void;
        onSetPayee: (ids: string[], payee: { id: string } | null) => Promise<boolean>;
        showBankDescription?: boolean;
        showAccount?: boolean;
      },
      _ref: unknown,
    ) => (
      <tr
        data-testid={`row-${props.row.activity.id}`}
        data-bank={String(props.showBankDescription)}
        data-account={String(props.showAccount)}
      >
        <td>
          <button
            type="button"
            data-testid={`edit-${props.row.activity.id}`}
            onClick={() => props.onEdit(props.row)}
          >
            edit
          </button>
          <button
            type="button"
            data-testid={`select-${props.row.activity.id}`}
            onClick={() => props.onToggleSelect(props.row.activity.id)}
          >
            select
          </button>
          <button
            type="button"
            data-testid={`payee-${props.row.activity.id}`}
            onClick={() => void props.onSetPayee([props.row.activity.id], { id: "p-1" })}
          >
            payee
          </button>
          <button
            type="button"
            data-testid={`no-payee-${props.row.activity.id}`}
            onClick={() => void props.onSetPayee([props.row.activity.id], null)}
          >
            no payee
          </button>
        </td>
      </tr>
    ),
  );
  TransactionRow.displayName = "TransactionRow";
  return { TransactionRow };
});

describe("SpendingTransactionsTab transfer edit", () => {
  beforeEach(() => {
    mocks.getTransferPairForActivity.mockReset().mockResolvedValue({
      transferOut: mocks.transferOut,
      transferIn: {
        ...mocks.transferOut,
        id: "in-1",
        accountId: EUR_ACCOUNT,
        activityType: "TRANSFER_IN",
        currency: "EUR",
        amount: "920",
      },
    });
    mocks.createActivity.mockReset();
    mocks.saveActivities.mockReset();
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("duplicates both legs of a same-account exchange through the atomic bulk API", async () => {
    const transferIn = {
      ...mocks.transferOut,
      id: "in-1",
      activityType: "TRANSFER_IN",
      currency: "EUR",
      amount: "920",
    };
    mocks.getTransferPairForActivity.mockResolvedValue({
      transferOut: mocks.transferOut,
      transferIn,
    });
    mocks.saveActivities.mockResolvedValue({
      created: [mocks.transferOut, transferIn],
      errors: [],
    });
    render(<SpendingTransactionsTab />);
    const duplicateOptions = mocks.useMutation.mock.calls[0][0] as {
      mutationFn: (row: TransactionRowVM) => Promise<unknown>;
    };
    await duplicateOptions.mutationFn({
      activity: {
        ...mocks.transferOut,
        activityType: ActivityType.TRANSFER_OUT,
        status: ActivityStatus.POSTED,
        cashFlowBucket: "neutral",
      },
      category: null,
      splitCount: 0,
      needsReview: false,
    });
    expect(mocks.createActivity).not.toHaveBeenCalled();
    expect(mocks.saveActivities).toHaveBeenCalledWith({
      creates: [
        expect.objectContaining({
          activityType: "TRANSFER_OUT",
          amount: "1000",
          currency: "USD",
          accountId: USD_ACCOUNT,
        }),
        expect.objectContaining({
          activityType: "TRANSFER_IN",
          amount: "920",
          currency: "EUR",
          accountId: USD_ACCOUNT,
        }),
      ],
    });
  });

  it.each(["Original notes\nSecond line", "", undefined])(
    "duplicates with today's date and preserves notes %j",
    async (notes) => {
      vi.useFakeTimers({ toFake: ["Date"] });
      const now = new Date(2026, 9, 8, 23, 30);
      vi.setSystemTime(now);
      render(<SpendingTransactionsTab />);
      const duplicateOptions = mocks.useMutation.mock.calls[0][0] as {
        mutationFn: (row: TransactionRowVM) => Promise<unknown>;
      };
      const source = { ...mocks.transferOut, notes };

      await duplicateOptions.mutationFn({
        activity: {
          ...source,
          activityType: ActivityType.TRANSFER_OUT,
          status: ActivityStatus.POSTED,
          cashFlowBucket: "neutral",
        },
        category: null,
        splitCount: 0,
        needsReview: false,
      });

      expect(mocks.createActivity).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({
          activityDate: now.toISOString(),
          comment: notes,
          accountId: source.accountId,
          amount: source.amount,
          metadata: { flow: { is_external: false } },
        }),
      );
      expect(source.activityDate).toBe("2026-09-17T11:06:00.000Z");
      expect(source.notes).toBe(notes);
    },
  );

  it("duplicates an interest with its withholding tax and its lines (#2747)", async () => {
    render(<SpendingTransactionsTab />);
    const duplicateOptions = mocks.useMutation.mock.calls[0][0] as {
      mutationFn: (row: TransactionRowVM) => Promise<unknown>;
    };
    const charges = [{ category: "tax", label: "TDS", amount: "100" }];

    await duplicateOptions.mutationFn({
      activity: {
        ...mocks.transferOut,
        id: "interest-1",
        activityType: ActivityType.INTEREST,
        status: ActivityStatus.POSTED,
        amount: "900",
        tax: "100",
        metadata: { charges },
        cashFlowBucket: "income",
      },
      category: null,
      splitCount: 0,
      needsReview: false,
    });

    expect(mocks.createActivity).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ amount: "900", tax: "100", metadata: { charges } }),
    );
  });

  it("loads the counterpart leg when editing a linked transfer (#1563)", async () => {
    mocks.getTransferPairForActivity.mockResolvedValue({
      transferOut: {
        id: "out-1",
        accountId: USD_ACCOUNT,
        activityType: ActivityType.TRANSFER_OUT,
        status: ActivityStatus.POSTED,
        activityDate: "2026-09-17T11:06:00.000Z",
        amount: "1000",
        currency: "USD",
      },
      transferIn: {
        id: "in-1",
        accountId: EUR_ACCOUNT,
        activityType: ActivityType.TRANSFER_IN,
        status: ActivityStatus.POSTED,
        activityDate: "2026-09-17T11:06:00.000Z",
        amount: "920",
        currency: "EUR",
        fxRate: "0.92",
      },
    });

    render(<SpendingTransactionsTab />);

    (await screen.findByTestId("edit-out-1")).click();

    await waitFor(() => {
      expect(screen.getByTestId("activity-form")).toBeInTheDocument();
    });

    const activityForm = JSON.parse(
      screen.getByTestId("activity-form").textContent ?? "{}",
    ) as Record<string, unknown>;
    expect(activityForm).toMatchObject({
      id: "out-1",
      activityType: ActivityType.TRANSFER_OUT,
      counterpartAccountId: EUR_ACCOUNT,
      transferOutId: "out-1",
      transferInId: "in-1",
    });
    expect(mocks.getTransferPairForActivity).toHaveBeenCalledWith("out-1");
  });

  it("opens a one-sided transfer in the Spending form, where its type can change", async () => {
    const { sourceGroupId } = mocks.transferOut;
    Object.assign(mocks.transferOut, { sourceGroupId: undefined, transferLinkStatus: "unlinked" });
    try {
      render(<SpendingTransactionsTab />);
      (await screen.findByTestId("edit-out-1")).click();

      expect(await screen.findByTestId("cash-form")).toHaveTextContent("out-1");
      expect(screen.queryByTestId("activity-form")).not.toBeInTheDocument();
      expect(mocks.getTransferPairForActivity).not.toHaveBeenCalled();
    } finally {
      Object.assign(mocks.transferOut, { sourceGroupId, transferLinkStatus: undefined });
    }
  });

  it("keeps a one-sided transfer in another currency in the transfer editor", async () => {
    const { sourceGroupId } = mocks.transferOut;
    Object.assign(mocks.transferOut, {
      sourceGroupId: undefined,
      transferLinkStatus: "unlinked",
      currency: "EUR",
    });
    try {
      render(<SpendingTransactionsTab />);
      (await screen.findByTestId("edit-out-1")).click();

      expect(await screen.findByTestId("activity-form")).toBeInTheDocument();
      expect(screen.queryByTestId("cash-form")).not.toBeInTheDocument();
    } finally {
      Object.assign(mocks.transferOut, {
        sourceGroupId,
        transferLinkStatus: undefined,
        currency: "USD",
      });
    }
  });

  it("still opens single-leg when the pair cannot be resolved", async () => {
    mocks.getTransferPairForActivity.mockResolvedValue(null);

    render(<SpendingTransactionsTab />);

    (await screen.findByTestId("edit-out-1")).click();

    await waitFor(() => {
      expect(screen.getByTestId("activity-form")).toBeInTheDocument();
    });

    const activityForm = JSON.parse(
      screen.getByTestId("activity-form").textContent ?? "{}",
    ) as Record<string, unknown>;
    expect(activityForm.counterpartAccountId).toBeUndefined();
    expect(activityForm.sourceGroupId).toBe("group-1");
  });
});

describe("SpendingTransactionsTab selection", () => {
  beforeEach(() => {
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
  });

  // Row checkboxes hide until hovered; this attribute is what keeps them all
  // on screen while a selection exists.
  it("marks the table as selecting while any row is selected", async () => {
    const { container } = render(<SpendingTransactionsTab />);
    const select = await screen.findByTestId("select-out-1");
    const list = container.querySelector(".group\\/list");
    expect(list).not.toHaveAttribute("data-selecting");

    select.click();
    await waitFor(() => expect(list).toHaveAttribute("data-selecting"));

    select.click();
    await waitFor(() => expect(list).not.toHaveAttribute("data-selecting"));
  });
});

it("gives the amount filter the base currency", () => {
  render(<SpendingTransactionsTab />);
  expect(mocks.filterProps?.baseCurrency).toBe("CZK");
});

it("localizes category filter options but keeps IDs and renamed labels raw", async () => {
  mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
  const i18n = createInstance();
  await i18n.init({
    lng: "zh",
    resources: { zh: { common: zhCommon, taxonomies: zhCommonTaxonomies } },
  });
  mocks.translate = i18n.getFixedT("zh");
  mocks.categories = [
    {
      id: "cat_food",
      taxonomyId: "spending_categories",
      name: "Food & Dining",
      parentId: null,
      sortOrder: 0,
    },
    {
      id: "cat_groceries",
      taxonomyId: "spending_categories",
      name: "Groceries",
      parentId: "cat_food",
      sortOrder: 1,
    },
    {
      id: "cat_coffee",
      taxonomyId: "spending_categories",
      name: "My coffee",
      parentId: "cat_food",
      sortOrder: 2,
    },
  ] as TaxonomyCategory[];
  const original = structuredClone(mocks.categories);
  try {
    render(<SpendingTransactionsTab />);
    const labels = zhCommonTaxonomies.categoryNames.spending_categories;
    expect(mocks.filterProps?.categoryOptions).toEqual([
      { value: "cat_food", label: labels.cat_food },
    ]);
    expect(mocks.filterProps?.subcategoryOptions).toEqual([
      { value: "cat_groceries", label: `${labels.cat_food} / ${labels.cat_groceries}` },
      { value: "cat_coffee", label: `${labels.cat_food} / My coffee` },
    ]);
    expect(mocks.categories).toEqual(original);
  } finally {
    mocks.categories = [];
    mocks.translate = undefined;
  }
});

describe("SpendingTransactionsTab reimbursement split review", () => {
  const effect = {
    activityId: "income-1",
    removedSplits: 2,
    hasRetainedCategoryAssignment: true,
    fingerprint: "reviewed-income",
  };
  const row = {
    activity: {
      ...mocks.transferOut,
      id: "income-1",
      activityType: ActivityType.DEPOSIT,
      status: ActivityStatus.POSTED,
      cashFlowBucket: "income",
    },
    category: null,
    splitCount: 2,
    needsReview: false,
  } as TransactionRowVM;

  beforeEach(() => {
    vi.clearAllMocks();
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.updateActivity.mockResolvedValue({ ...row.activity, activityType: "CREDIT" });
    mocks.reviewActivitiesSplitEffects.mockReset().mockResolvedValue([[effect]]);
  });

  function mount() {
    render(
      <ActivitySplitReviewProvider>
        <SpendingTransactionsTab />
      </ActivitySplitReviewProvider>,
    );
    return mocks.useMutation.mock.calls[1][0] as {
      mutationFn: (row: TransactionRowVM) => Promise<unknown>;
      onError: (error: unknown) => void;
    };
  }

  it.each([false, true])(
    "reviews split removal before reimbursement (approve=%s)",
    async (approve) => {
      const options = mount();
      let result = Promise.resolve<unknown>(undefined);
      act(() => {
        result = options.mutationFn(row).catch((error) => {
          options.onError(error);
          return error;
        });
      });
      await screen.findByRole("alertdialog");
      expect(mocks.reviewActivitiesSplitEffects).toHaveBeenCalledExactlyOnceWith([
        expect.objectContaining({
          id: row.activity.id,
          activityType: "CREDIT",
          subtype: "REIMBURSEMENT",
        }),
      ]);
      expect(mocks.updateActivity).not.toHaveBeenCalled();
      fireEvent.click(
        screen.getByText(approve ? "spending:splitEditReview.confirm" : "common:cancel"),
      );
      let outcome: unknown;
      await act(async () => {
        outcome = await result;
      });
      if (approve) {
        const update = mocks.reviewActivitiesSplitEffects.mock.calls[0][0][0] as ActivityUpdate;
        expect(mocks.updateActivity).toHaveBeenCalledExactlyOnceWith({
          ...update,
          splitReview: [effect],
        });
      } else {
        expect(outcome).toBeInstanceOf(ActivityEditCancelled);
        expect(mocks.updateActivity).not.toHaveBeenCalled();
        expect(mocks.invalidateQueries).not.toHaveBeenCalled();
      }
      expect(mocks.toastError).not.toHaveBeenCalled();
      expect(mocks.toastSuccess).not.toHaveBeenCalled();
    },
  );

  it("opens the form on the row as saved, not on a synced row's earlier type", () => {
    // A synced transfer the user had retyped as a deposit: its source type
    // stays, and the user's type is an override.
    const synced = {
      ...row,
      activity: {
        ...row.activity,
        activityType: ActivityType.TRANSFER_IN,
        activityTypeOverride: ActivityType.DEPOSIT,
        sourceSystem: "SIMPLEFIN",
      },
    } as TransactionRowVM;
    const saved = {
      ...synced.activity,
      activityTypeOverride: "CREDIT",
      subtype: "REIMBURSEMENT",
      isUserModified: true,
    };
    const options = mount() as unknown as {
      onSuccess: (saved: unknown, row: TransactionRowVM) => void;
    };
    act(() => options.onSuccess(saved, synced));

    const form = mocks.formProps.mock.lastCall?.[0] as {
      open: boolean;
      activity: TransactionRowVM["activity"];
    };
    expect(form.open).toBe(true);
    expect(form.activity).toMatchObject({
      id: "income-1",
      activityType: ActivityType.TRANSFER_IN,
      activityTypeOverride: "CREDIT",
      subtype: "REIMBURSEMENT",
      cashFlowBucket: "spending",
    });
    expect(mocks.toastSuccess).toHaveBeenCalledWith("spending:txTab.markedReimbursement");
  });

  it("drops an override the save cleared", () => {
    // An older manual row with an override: the save replaces it with the
    // reimbursement itself, and the server sends the override as null.
    const legacy = {
      ...row,
      activity: { ...row.activity, activityTypeOverride: ActivityType.DEPOSIT },
    } as TransactionRowVM;
    const saved = {
      ...legacy.activity,
      activityType: "CREDIT",
      activityTypeOverride: null,
      subtype: "REIMBURSEMENT",
    };
    const options = mount() as unknown as {
      onSuccess: (saved: unknown, row: TransactionRowVM) => void;
    };
    act(() => options.onSuccess(saved, legacy));

    const form = mocks.formProps.mock.lastCall?.[0] as {
      activity: TransactionRowVM["activity"];
    };
    expect(form.activity).toMatchObject({
      activityType: "CREDIT",
      activityTypeOverride: null,
      subtype: "REIMBURSEMENT",
    });
  });

  it("does not write when review fails and keeps ordinary error reporting", async () => {
    mocks.reviewActivitiesSplitEffects.mockRejectedValue(new Error("Review unavailable"));
    const options = mount();
    await expect(options.mutationFn(row)).rejects.toThrow("Review unavailable");
    options.onError(new Error("Review unavailable"));
    expect(mocks.updateActivity).not.toHaveBeenCalled();
    expect(mocks.toastError).toHaveBeenCalledWith("spending:txTab.markReimbursementFailed");
  });
});

describe("SpendingTransactionsTab approve", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.saveActivities.mockReset().mockResolvedValue({ errors: [] });
    mocks.moreItems = [];
    // Nothing to remove: the preview echoes a harmless effect per row.
    mocks.reviewActivitiesSplitEffects
      .mockReset()
      .mockImplementation(async (updates: ActivityUpdate[]) =>
        updates.map((u) => [
          {
            activityId: u.id,
            removedSplits: 0,
            hasRetainedCategoryAssignment: false,
            fingerprint: `fp-${u.id}`,
          },
        ]),
      );
  });

  const mount = () => {
    const view = render(
      <ActivitySplitReviewProvider>
        <SpendingTransactionsTab />
      </ActivitySplitReviewProvider>,
    );
    const options = mocks.useMutation.mock.calls[2][0] as {
      mutationFn: (rows: TransactionRowVM[]) => Promise<unknown>;
      onError: (error: unknown, rows: TransactionRowVM[]) => void;
      onSuccess: (result: unknown, rows: TransactionRowVM[]) => void;
    };
    return { ...view, options };
  };

  const reviewRow = (id: string, status: string) =>
    ({
      activity: {
        ...mocks.transferOut,
        id,
        activityType: ActivityType.WITHDRAWAL,
        status,
        needsReview: true,
      },
      category: null,
      splitCount: 0,
      needsReview: true,
    }) as TransactionRowVM;

  // Approving sends only the review fields, so nothing else on the row can
  // change; a draft is posted, as the grid's Approve does.
  it("clears the review flag and posts a draft", async () => {
    const { options } = mount();

    await options.mutationFn([
      reviewRow("posted-1", ActivityStatus.POSTED),
      reviewRow("draft-1", ActivityStatus.DRAFT),
    ]);

    const base = {
      accountId: "acct-usd",
      activityType: ActivityType.WITHDRAWAL,
      activityDate: mocks.transferOut.activityDate,
      currency: "USD",
      needsReview: false,
    };
    const review = (id: string) => [expect.objectContaining({ fingerprint: `fp-${id}` })];
    expect(mocks.saveActivities).toHaveBeenCalledExactlyOnceWith({
      updates: [
        { id: "posted-1", ...base, splitReview: review("posted-1") },
        { id: "draft-1", ...base, status: ActivityStatus.POSTED, splitReview: review("draft-1") },
      ],
    });
  });

  it("keeps the type a synced row was given", async () => {
    const { options } = mount();
    const row = reviewRow("synced-1", ActivityStatus.POSTED);
    row.activity = {
      ...row.activity,
      activityType: ActivityType.DEPOSIT,
      activityTypeOverride: "CREDIT",
    };

    await options.mutationFn([row]);

    expect(mocks.saveActivities).toHaveBeenCalledExactlyOnceWith({
      updates: [expect.objectContaining({ id: "synced-1", activityType: "CREDIT" })],
    });
  });

  // The server takes both legs of a transfer in one request. Sent apart, the
  // first would approve both, and the second be refused as out of date.
  it("sends both legs of a linked transfer in one request", async () => {
    const { options } = mount();
    const leg = (id: string, activityType: string) => {
      const row = reviewRow(id, ActivityStatus.POSTED);
      row.activity = { ...row.activity, activityType, sourceGroupId: "pair-1" };
      return row;
    };

    await options.mutationFn([
      leg("out-leg", ActivityType.TRANSFER_OUT),
      leg("in-leg", ActivityType.TRANSFER_IN),
    ]);

    expect(mocks.saveActivities).toHaveBeenCalledExactlyOnceWith({
      updates: [
        expect.objectContaining({ id: "out-leg" }),
        expect.objectContaining({ id: "in-leg" }),
      ],
    });
  });

  // The server reports refused rows in its result rather than failing the call.
  it("reports a refused approval with the server's reason", async () => {
    mocks.saveActivities.mockResolvedValue({
      errors: [{ id: "posted-1", action: "update", message: "Activity changed" }],
    });
    const { options } = mount();
    const rows = [reviewRow("posted-1", ActivityStatus.POSTED)];

    const error = await options.mutationFn(rows).catch((e: unknown) => e);
    options.onError(error, rows);

    expect(mocks.toastError).toHaveBeenCalledExactlyOnceWith("spending:txTab.approveFailedCount", {
      description: "-> Revolut (EUR): Activity changed",
    });
  });

  // One refused row stops them all, so the message has to say which.
  it("names the refused rows, and gives each reason once", async () => {
    const reason = "TAX activities are not supported for credit card accounts";
    const named = (id: string, texts: object) => {
      const row = reviewRow(id, ActivityStatus.DRAFT);
      row.activity = { ...row.activity, notes: undefined, ...texts };
      return row;
    };
    mocks.saveActivities.mockResolvedValue({
      errors: ["tax-1", "tax-2"].map((id) => ({ id, action: "update", message: reason })),
    });
    const { options } = mount();

    await expect(
      options.mutationFn([
        named("fine-1", { description: "GROCER 12" }),
        named("tax-1", { description: "CARD TAX 0412" }),
        named("tax-2", { description: "TAX 88", payee: { id: "p-1", name: "City Office" } }),
      ]),
    ).rejects.toThrow(new Error(`CARD TAX 0412, City Office: ${reason}`));
  });

  it("leaves out a row with no amount, and approves the rest", async () => {
    const pending = { activityType: "WITHDRAWAL", sourceGroupId: undefined, needsReview: true };
    mocks.moreItems = [
      { ...mocks.transferOut, ...pending, id: "whole-1" },
      { ...mocks.transferOut, ...pending, id: "blank-1", status: "DRAFT", amount: null },
    ];
    mount();
    for (const id of ["whole-1", "blank-1"]) {
      fireEvent.click(await screen.findByTestId(`select-${id}`));
    }

    act(() => mocks.bulkProps?.onApprove?.());

    expect(mocks.toastError).toHaveBeenCalledExactlyOnceWith(
      "activity:datagrid.approve_missing_amount",
      { description: "activity:datagrid.approve_missing_amount_description" },
    );
    expect(mocks.mutation.mutate).toHaveBeenCalledExactlyOnceWith([
      expect.objectContaining({ activity: expect.objectContaining({ id: "whole-1" }) }),
    ]);
  });

  it("deselects only the rows it approved", async () => {
    const { container, options } = mount();
    const list = container.querySelector(".group\\/list");

    (await screen.findByTestId("select-out-1")).click();
    await waitFor(() => expect(list).toHaveAttribute("data-selecting"));
    // Another row approved from its menu leaves the selection alone.
    act(() => options.onSuccess(undefined, [reviewRow("other-1", ActivityStatus.POSTED)]));
    expect(list).toHaveAttribute("data-selecting");
    act(() => options.onSuccess(undefined, [reviewRow("out-1", ActivityStatus.POSTED)]));
    expect(list).not.toHaveAttribute("data-selecting");
  });

  // A row that changed since the list loaded (another device moved it, say)
  // could lose its splits; the approval asks first, as a save does.
  it("asks before an approval would remove splits, and sends nothing on cancel", async () => {
    mocks.reviewActivitiesSplitEffects.mockResolvedValue([
      [
        {
          activityId: "posted-1",
          removedSplits: 2,
          hasRetainedCategoryAssignment: true,
          fingerprint: "fp",
        },
      ],
    ]);
    const { options } = mount();
    const row = reviewRow("posted-1", ActivityStatus.POSTED);
    let result = Promise.resolve<unknown>(undefined);
    act(() => {
      result = options.mutationFn([row]).catch((error) => {
        options.onError(error, [row]);
        return error;
      });
    });

    await screen.findByRole("alertdialog");
    fireEvent.click(screen.getByText("common:cancel"));
    await act(async () => {
      await result;
    });

    expect(mocks.saveActivities).not.toHaveBeenCalled();
    expect(mocks.toastError).not.toHaveBeenCalled();
  });
});

describe("SpendingTransactionsTab view switch", () => {
  beforeEach(() => {
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.compactViewport = false;
    localStorage.clear();
  });

  it("switches a desktop list to the grid", async () => {
    render(<SpendingTransactionsTab />);
    expect(screen.queryByTestId("spending-grid")).not.toBeInTheDocument();

    render(<>{mocks.filterProps?.endControl}</>);
    fireEvent.click(screen.getByTestId("spending-edit-mode-toggle"));

    expect(await screen.findByTestId("spending-grid")).toBeInTheDocument();
  });

  it("keeps the list, without the switch, on a compact screen", async () => {
    render(<SpendingTransactionsTab />);
    render(<>{mocks.filterProps?.endControl}</>);
    fireEvent.click(screen.getByTestId("spending-edit-mode-toggle"));
    await screen.findByTestId("spending-grid");

    // The grid stays the stored choice...
    cleanup();
    render(<SpendingTransactionsTab />);
    expect(await screen.findByTestId("spending-grid")).toBeInTheDocument();

    // ...but a compact screen shows the list.
    cleanup();
    mocks.compactViewport = true;
    render(<SpendingTransactionsTab />);
    expect(mocks.filterProps?.endControl).toBeUndefined();
    expect(screen.queryByTestId("spending-grid")).not.toBeInTheDocument();
    expect(await screen.findByTestId("select-out-1")).toBeInTheDocument();
  });

  it("drops the list's checked rows when switching to the grid", async () => {
    render(<SpendingTransactionsTab />);
    fireEvent.click(await screen.findByTestId("select-out-1"));
    await waitFor(() => expect(mocks.filterProps?.selectedNet.byCurrency).toHaveLength(1));

    render(<>{mocks.filterProps?.endControl}</>);
    fireEvent.click(screen.getByTestId("spending-edit-mode-toggle"));

    await screen.findByTestId("spending-grid");
    expect(mocks.filterProps?.selectedNet.byCurrency).toHaveLength(0);
  });

  it("steps back to the last page when the grid has fewer pages", async () => {
    render(<SpendingTransactionsTab />);
    render(<>{mocks.filterProps?.endControl}</>);
    fireEvent.click(screen.getByTestId("spending-edit-mode-toggle"));
    await screen.findByTestId("spending-grid");

    // The mocked search has one page.
    act(() => mocks.gridProps?.onPageChange(3));
    await waitFor(() => expect(mocks.gridProps?.pageIndex).toBe(0));
  });
});

describe("SpendingTransactionsTab display options", () => {
  const shown = () =>
    mocks.filterProps?.displayOptions.map((option) => [option.label, option.checked]);

  beforeEach(() => {
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.compactViewport = false;
    mocks.moreItems = [];
    localStorage.clear();
  });
  afterEach(() => {
    mocks.moreItems = [];
  });

  it("turns the bank description off from the list header, and remembers it", async () => {
    const user = userEvent.setup();
    render(<SpendingTransactionsTab />);
    await user.click(screen.getByRole("button", { name: "ui:dataTable.columns" }));
    await user.click(
      await screen.findByRole("checkbox", { name: "spending:txTab.bankDescription" }),
    );
    expect(shown()).toEqual([["spending:txTab.bankDescription", false]]);
    expect(screen.getByTestId("row-out-1")).toHaveAttribute("data-bank", "false");

    cleanup();
    render(<SpendingTransactionsTab />);
    expect(shown()).toEqual([["spending:txTab.bankDescription", false]]);
    expect(screen.getByTestId("row-out-1")).toHaveAttribute("data-bank", "false");
  });

  it("moves and hides columns from the list header, and remembers both", async () => {
    const user = userEvent.setup();
    const heads = () =>
      screen
        .getAllByRole("columnheader")
        .map((head) => head.textContent)
        .filter(Boolean);
    const [time, name, category, amount] = [
      "spending:txTab.time",
      "spending:txTab.nameNotes",
      "spending:filters.category",
      "common:amount",
    ];
    // Saved before the panel existed: every column shows.
    localStorage.setItem(
      "spending-list-display",
      JSON.stringify({ bankDescription: true, account: true, balance: true }),
    );
    render(<SpendingTransactionsTab />);
    expect(heads()).toEqual([time, name, category, amount]);

    await user.click(screen.getByRole("button", { name: "ui:dataTable.columns" }));
    // Name and amount can move, but always show.
    for (const label of [name, amount]) {
      expect(await screen.findByRole("checkbox", { name: label })).toHaveAttribute(
        "aria-disabled",
        "true",
      );
    }
    await user.click(screen.getAllByRole("button", { name: "ui:dataTable.moveColumnDown" })[0]);
    expect(heads()).toEqual([name, time, category, amount]);
    await user.click(screen.getByRole("checkbox", { name: category }));
    expect(heads()).toEqual([name, time, amount]);
    // Hiding a column leaves what the rows show as it was.
    expect(screen.getByTestId("row-out-1")).toHaveAttribute("data-bank", "true");

    cleanup();
    render(<SpendingTransactionsTab />);
    expect(heads()).toEqual([name, time, amount]);
  });

  it("offers the account only when the list spans several", () => {
    mocks.moreItems = [{ ...mocks.transferOut, id: "out-2", accountId: "acc-other" }];
    render(<SpendingTransactionsTab />);
    expect(shown()).toEqual([
      ["spending:txTab.bankDescription", true],
      ["common:account", true],
    ]);
    expect(screen.getByTestId("row-out-1")).toHaveAttribute("data-account", "true");

    act(() => mocks.filterProps?.displayOptions[1]?.onChange(false));
    expect(screen.getByTestId("row-out-1")).toHaveAttribute("data-account", "false");
  });

  it("offers the balance only when rows carry one, and drops its column when off", async () => {
    mocks.moreItems = [{ ...mocks.transferOut, id: "out-2", cashBalance: "850" }];
    render(<SpendingTransactionsTab />);
    expect(shown()).toContainEqual(["activity:table_balance", true]);
    const columns = screen.getAllByRole("columnheader").length;

    act(() => mocks.filterProps?.displayOptions.at(-1)?.onChange(false));
    expect(shown()).toContainEqual(["activity:table_balance", false]);
    expect(screen.getAllByRole("columnheader")).toHaveLength(columns - 1);
  });
});

describe("SpendingTransactionsTab date filter", () => {
  const storageKey = profilePreferenceKey(ACTIVITY_DATE_RANGE_KEY);

  beforeEach(() => {
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.searchParams = new URLSearchParams();
    mocks.setSearchParams.mockReset();
    localStorage.clear();
  });

  afterEach(() => {
    mocks.searchParams = new URLSearchParams();
  });

  it("shows all dates when nothing is stored or linked", () => {
    render(<SpendingTransactionsTab />);

    expect(mocks.filterProps?.dateRange).toBeUndefined();
  });

  it("restores the date the Investments tab stores", () => {
    localStorage.setItem(storageKey, JSON.stringify({ from: "2026-03-01", to: "2026-03-31" }));

    render(<SpendingTransactionsTab />);

    expect(mocks.filterProps?.dateRange).toEqual({
      from: new Date(2026, 2, 1),
      to: new Date(2026, 2, 31),
    });
  });

  it("uses the app timezone for both Last 7 days query boundaries", () => {
    // Pick a zone with a different offset without changing the process timezone.
    const systemIsUtc = new Date(2026, 10, 27).getTimezoneOffset() === 0;
    mocks.timezone = systemIsUtc ? "America/Toronto" : "UTC";
    try {
      render(<SpendingTransactionsTab />);
      const preset = resolveDatePeriodPreset(
        "last7Days",
        ((key: string) => key) as TFunction,
        mocks.timezone,
        new Date("2026-12-03T17:00:00Z"),
      );
      act(() => mocks.filterProps?.onDateRangeChange(preset.range));

      expect(JSON.parse(localStorage.getItem(storageKey) ?? "null")).toEqual({
        from: "2026-11-27",
        to: "2026-12-03",
      });
      expect(useCashActivityPage).toHaveBeenLastCalledWith(
        expect.objectContaining({
          startDate: systemIsUtc ? "2026-11-27T05:00:00.000Z" : "2026-11-27T00:00:00.000Z",
          endDate: systemIsUtc ? "2026-12-04T04:59:59.999Z" : "2026-12-03T23:59:59.999Z",
        }),
        expect.anything(),
      );
    } finally {
      mocks.timezone = undefined;
    }
  });

  it("lets dates from a link win over the stored date", () => {
    localStorage.setItem(storageKey, JSON.stringify({ from: "2026-03-01", to: "2026-03-31" }));
    mocks.searchParams = new URLSearchParams("tab=spending&from=2026-05-01&to=2026-05-31");

    render(<SpendingTransactionsTab />);

    expect(mocks.filterProps?.dateRange).toEqual({
      from: new Date(2026, 4, 1),
      to: new Date(2026, 4, 31),
    });
  });

  it("stores a changed date for both tabs and drops the link's dates", () => {
    mocks.searchParams = new URLSearchParams("tab=spending&from=2026-05-01&to=2026-05-31&q=rent");
    render(<SpendingTransactionsTab />);

    act(() => mocks.filterProps?.onDateRangeChange({ from: new Date(2026, 6, 1), to: undefined }));

    expect(JSON.parse(localStorage.getItem(storageKey) ?? "null")).toEqual({ from: "2026-07-01" });
    const update = mocks.setSearchParams.mock.calls.at(-1)?.[0] as (
      prev: URLSearchParams,
    ) => URLSearchParams;
    expect(update(mocks.searchParams).toString()).toBe("tab=spending&q=rent");
  });

  it("changes a stored date without touching the URL", async () => {
    mocks.searchParams = new URLSearchParams("tab=spending");
    render(<SpendingTransactionsTab />);

    act(() => mocks.filterProps?.onDateRangeChange({ from: undefined, to: new Date(2026, 7, 15) }));

    await waitFor(() =>
      expect(mocks.filterProps?.dateRange).toEqual({ from: undefined, to: new Date(2026, 7, 15) }),
    );
    expect(JSON.parse(localStorage.getItem(storageKey) ?? "null")).toEqual({ to: "2026-08-15" });
    expect(mocks.setSearchParams).not.toHaveBeenCalled();
  });
});

describe("SpendingTransactionsTab for one account", () => {
  const storageKey = profilePreferenceKey(ACTIVITY_DATE_RANGE_KEY);
  const lastRequest = () => mocks.seeRequest.mock.lastCall?.[0] as Record<string, unknown>;

  beforeEach(() => {
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.compactViewport = false;
    mocks.searchParams = new URLSearchParams();
    mocks.setSearchParams.mockReset();
    mocks.seeRequest.mockClear();
    localStorage.clear();
  });
  afterEach(() => {
    mocks.searchParams = new URLSearchParams();
  });

  it("lists that account, whatever the page's URL and the stored date say", () => {
    localStorage.setItem(storageKey, JSON.stringify({ from: "2026-03-01", to: "2026-03-31" }));
    mocks.searchParams = new URLSearchParams(
      `account=${EUR_ACCOUNT}&q=rent&flows=income&from=2026-05-01&to=2026-05-31`,
    );
    render(<SpendingTransactionsTab accountId={USD_ACCOUNT} />);

    expect(lastRequest()).toMatchObject({ accountIds: [USD_ACCOUNT] });
    expect(lastRequest().search).toBeUndefined();
    expect(lastRequest().cashFlowBuckets).toBeUndefined();
    expect(lastRequest().startDate).toBeUndefined();
    expect(lastRequest().endDate).toBeUndefined();
  });

  it("keeps its filters out of the URL and the stored date", async () => {
    render(<SpendingTransactionsTab accountId={USD_ACCOUNT} />);

    act(() => {
      mocks.filterProps?.onStatusFilterChange("needs_review");
      mocks.filterProps?.onDateRangeChange({ from: new Date(2026, 6, 1), to: undefined });
    });

    await waitFor(() => expect(lastRequest().startDate).toBeDefined());
    expect(lastRequest()).toMatchObject({ accountIds: [USD_ACCOUNT] });
    expect(mocks.setSearchParams).not.toHaveBeenCalled();
    expect(localStorage.getItem(storageKey)).toBeNull();
  });

  it("doesn't count its account as a filter, and keeps it on Clear all", async () => {
    render(<SpendingTransactionsTab accountId={USD_ACCOUNT} />);
    expect(mocks.filterProps?.singleAccount).toBe(true);
    expect(mocks.filterProps?.filtersActive).toBe(false);

    act(() => mocks.filterProps?.onStatusFilterChange("needs_review"));
    await waitFor(() => expect(mocks.filterProps?.filtersActive).toBe(true));
    act(() => mocks.filterProps?.onClearAll());

    await waitFor(() => expect(mocks.filterProps?.filtersActive).toBe(false));
    expect(lastRequest()).toMatchObject({ accountIds: [USD_ACCOUNT] });
  });

  it("shows the list, with its action in place of the switch, when the grid is the stored view", async () => {
    render(<SpendingTransactionsTab />);
    render(<>{mocks.filterProps?.endControl}</>);
    fireEvent.click(screen.getByTestId("spending-edit-mode-toggle"));
    await screen.findByTestId("spending-grid");
    cleanup();

    render(<SpendingTransactionsTab accountId={USD_ACCOUNT} action="Explore" />);

    expect(await screen.findByTestId("select-out-1")).toBeInTheDocument();
    expect(screen.queryByTestId("spending-grid")).not.toBeInTheDocument();
    expect(mocks.filterProps?.endControl).toBe("Explore");
  });

  it("starts a new transaction on that account", () => {
    render(<SpendingTransactionsTab accountId={USD_ACCOUNT} />);

    expect(mocks.formProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ defaultAccountId: USD_ACCOUNT }),
    );
  });
});

describe("SpendingTransactionsTab payees", () => {
  beforeEach(() => {
    localStorage.clear();
    mocks.compactViewport = false;
    mocks.useMutation.mockReset().mockReturnValue(mocks.mutation);
    mocks.setPayees.mockReset().mockResolvedValue(undefined);
    mocks.resumePayees.mockReset().mockResolvedValue(undefined);
    mocks.offerPayee.mockReset();
    mocks.toastSuccess.mockReset();
    mocks.moreItems = ["w-1", "w-2"].map((id) => ({
      ...mocks.transferOut,
      id,
      activityType: "WITHDRAWAL",
      sourceGroupId: null,
      cashFlowBucket: "spending",
      payeeByHand: id === "w-2",
    }));
  });
  afterEach(() => {
    mocks.moreItems = [];
    mocks.searchParams = new URLSearchParams("");
  });

  it("keeps a link's cash flow filter, shows it, and ignores unknown flows", () => {
    mocks.searchParams = new URLSearchParams("flows=income,bogus");
    render(<SpendingTransactionsTab />);
    expect(mocks.seeRequest.mock.lastCall?.[0].cashFlowBuckets).toEqual(["income"]);
    expect(mocks.filterProps?.selectedFlows).toEqual(new Set(["income", "bogus"]));
    expect(mocks.filterProps?.filtersActive).toBe(true);
    act(() => mocks.filterProps?.onClearAll());
    expect(mocks.seeRequest.mock.lastCall?.[0].cashFlowBuckets).toBeUndefined();
  });

  it("filters by payee, or by having none", () => {
    render(<SpendingTransactionsTab />);
    expect(mocks.filterProps?.payeeOptions).toEqual([
      { value: "__none__", label: "spending:payees.clear" },
      { value: "p-1", label: "Cafe" },
    ]);
    expect(mocks.filterProps?.filtersActive).toBe(false);
    act(() => mocks.filterProps?.onPayeesChange(new Set(["p-1", "__none__"])));
    expect(mocks.seeRequest.mock.lastCall?.[0].payeeIds).toEqual(["__none__", "p-1"]);
    expect(mocks.filterProps?.filtersActive).toBe(true);
    act(() => mocks.filterProps?.onClearAll());
    expect(mocks.seeRequest.mock.lastCall?.[0].payeeIds).toBeUndefined();
  });

  it("changes the selection's payees in one call, without transfers, and keeps it on failure", async () => {
    // A transfer between the user's accounts whose payee was set before it was linked.
    mocks.moreItems.push({ ...mocks.transferOut, id: "out-2", payeeByHand: true });
    render(<SpendingTransactionsTab />);
    const select = async (id: string) => fireEvent.click(await screen.findByTestId(`select-${id}`));
    for (const id of ["out-1", "w-1", "w-2"]) await select(id);
    mocks.setPayees.mockRejectedValueOnce(new Error("offline"));
    await act(async () => mocks.bulkProps?.onSetPayee({ id: "p-1" }));
    expect(screen.getByTestId("bulk-bar")).toBeInTheDocument();
    expect(mocks.toastSuccess).not.toHaveBeenCalled();

    await act(async () => mocks.bulkProps?.onSetPayee(null));
    expect(mocks.setPayees.mock.calls).toEqual([
      [{ activityIds: ["w-1", "w-2"], payee: { id: "p-1" } }],
      [{ activityIds: ["w-1", "w-2"], payee: null }],
    ]);
    expect(mocks.toastSuccess).toHaveBeenCalledOnce();
    expect(screen.queryByTestId("bulk-bar")).not.toBeInTheDocument();

    // Only a payee set by hand can be reset, also in a mixed selection.
    await select("w-1");
    await select("out-2");
    expect(mocks.bulkProps?.onResumePayee).toBeUndefined();
    await select("w-2");
    await act(async () => mocks.bulkProps?.onResumePayee?.());
    expect(mocks.resumePayees).toHaveBeenCalledExactlyOnceWith(["w-2"]);
    expect(mocks.offerPayee).not.toHaveBeenCalled();
  });

  it("offers to undo a reset, which sets each payee by hand as it was", async () => {
    mocks.moreItems = [
      { ...mocks.moreItems[0], id: "w-1", payeeByHand: true, payee: { id: "p-1", name: "Cafe" } },
      { ...mocks.moreItems[0], id: "w-2", payeeByHand: true, payee: null },
      { ...mocks.moreItems[0], id: "w-3", payeeByHand: true, payee: { id: "p-1", name: "Cafe" } },
      { ...mocks.moreItems[0], id: "w-4", payeeByHand: false, payee: { id: "p-1", name: "Cafe" } },
    ];
    render(<SpendingTransactionsTab />);
    for (const id of ["w-1", "w-2", "w-3", "w-4"]) {
      fireEvent.click(await screen.findByTestId(`select-${id}`));
    }
    await act(async () => mocks.bulkProps?.onResumePayee?.());
    expect(mocks.resumePayees).toHaveBeenCalledExactlyOnceWith(["w-1", "w-2", "w-3"]);
    expect(mocks.setPayees).not.toHaveBeenCalled();
    const [, options] = mocks.toastSuccess.mock.lastCall as [
      string,
      { action: { label: string; onClick: () => void } },
    ];
    expect(options.action.label).toBe("spending:payeeSuggestions.undo");

    await act(async () => options.action.onClick());
    // One call per payee, and one for the rows the user had cleared. The reset
    // changed no category, so neither does putting the payees back.
    expect(mocks.setPayees.mock.calls).toEqual([
      [{ activityIds: ["w-1", "w-3"], payee: { id: "p-1" }, categorize: false }],
      [{ activityIds: ["w-2"], payee: null, categorize: false }],
    ]);
    // Putting a payee back is not a new choice to follow up on.
    expect(mocks.offerPayee).not.toHaveBeenCalled();
  });

  it("keeps a payee chosen by hand after the reset when the reset is undone", async () => {
    const row = (id: string, payeeByHand: boolean, payee: string) => ({
      ...mocks.moreItems[0],
      id,
      payeeByHand,
      payee: { id: payee, name: payee },
    });
    mocks.moreItems = [row("w-1", true, "p-1"), row("w-2", true, "p-1")];
    const { rerender } = render(<SpendingTransactionsTab />);
    for (const id of ["w-1", "w-2"]) {
      fireEvent.click(await screen.findByTestId(`select-${id}`));
    }
    await act(async () => mocks.bulkProps?.onResumePayee?.());
    const [, options] = mocks.toastSuccess.mock.lastCall as [
      string,
      { action: { onClick: () => void } },
    ];
    // The reset found a payee for one row, and the user then chose another for the other.
    mocks.moreItems = [row("w-1", false, "p-9"), row("w-2", true, "p-2")];
    rerender(<SpendingTransactionsTab />);

    await act(async () => options.action.onClick());
    expect(mocks.setPayees.mock.calls).toEqual([
      [{ activityIds: ["w-1"], payee: { id: "p-1" }, categorize: false }],
    ]);
  });

  it("puts the other payees back when one of them fails on undo", async () => {
    const byHand = (id: string, payee: string) => ({
      ...mocks.moreItems[0],
      id,
      payeeByHand: true,
      payee: { id: payee, name: payee },
    });
    mocks.moreItems = [byHand("w-1", "p-1"), byHand("w-2", "p-2"), byHand("w-3", "p-3")];
    render(<SpendingTransactionsTab />);
    for (const id of ["w-1", "w-2", "w-3"]) {
      fireEvent.click(await screen.findByTestId(`select-${id}`));
    }
    await act(async () => mocks.bulkProps?.onResumePayee?.());
    const [, options] = mocks.toastSuccess.mock.lastCall as [
      string,
      { action: { onClick: () => void } },
    ];
    mocks.toastSuccess.mockClear();
    mocks.setPayees
      .mockResolvedValueOnce(undefined)
      .mockRejectedValueOnce(new Error("gone"))
      .mockResolvedValueOnce(undefined);

    await act(async () => options.action.onClick());
    expect(mocks.setPayees.mock.lastCall).toEqual([
      { activityIds: ["w-3"], payee: { id: "p-3" }, categorize: false },
    ]);
    expect(mocks.toastSuccess).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("setCount"));
  });

  it("offers no undo for a payee change that reset nothing", async () => {
    render(<SpendingTransactionsTab />);
    fireEvent.click(await screen.findByTestId("select-w-1"));
    await act(async () => mocks.bulkProps?.onSetPayee({ id: "p-1" }));
    expect(mocks.toastSuccess).toHaveBeenCalledExactlyOnceWith(expect.any(String), undefined);
  });

  it('offers to undo "No payee", which puts each payee back with its source', async () => {
    mocks.restoreCleared.mockReset();
    mocks.moreItems[0] = {
      ...mocks.moreItems[0],
      payeeLink: { payeeId: "p-1", source: "rule" },
    } as (typeof mocks.moreItems)[number];
    render(<SpendingTransactionsTab />);
    for (const id of ["w-1", "w-2"]) fireEvent.click(await screen.findByTestId(`select-${id}`));
    await act(async () => mocks.bulkProps?.onSetPayee(null));
    expect(mocks.setPayees).toHaveBeenCalledExactlyOnceWith({
      activityIds: ["w-1", "w-2"],
      payee: null,
    });
    const { action } = mocks.toastSuccess.mock.lastCall![1] as { action: { onClick: () => void } };
    expect(mocks.restoreCleared).not.toHaveBeenCalled();
    act(() => action.onClick());
    // The row a rule found is the rule's again, and the one without a payee row has none.
    expect(mocks.restoreCleared).toHaveBeenCalledExactlyOnceWith([
      { activityId: "w-1", link: { payeeId: "p-1", source: "rule" } },
      { activityId: "w-2", link: null },
    ]);
  });

  it("offers similar rows after one row gets a payee, once it is saved", async () => {
    render(<SpendingTransactionsTab />);
    const click = async (id: string) =>
      act(async () => void fireEvent.click(await screen.findByTestId(id)));
    mocks.setPayees.mockRejectedValueOnce(new Error("offline"));
    await click("payee-w-1");
    await click("no-payee-w-1");
    expect(mocks.setPayees).toHaveBeenCalledTimes(2);
    expect(mocks.offerPayee).not.toHaveBeenCalled();
    await click("payee-w-1");
    expect(mocks.offerPayee).toHaveBeenCalledExactlyOnceWith("w-1");
  });
});
