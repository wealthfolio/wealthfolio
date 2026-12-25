import { getAccounts } from "@/adapters";
import { ActionPalette, type ActionPaletteGroup } from "@/components/action-palette";
import { PhoneSelectionAction, PhoneSelectionBar } from "@/components/phone-selection";
import { SwipablePage, type SwipablePageView } from "@/components/page";
import {
  SpendingTransactionsTab,
  type SpendingTransactionsTabHandle,
} from "@/features/spending/components/spending-transactions-tab";
import { DeleteTransactionsDialog } from "@/features/spending/components/delete-transactions-dialog";
import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import { SyncButton } from "@/features/wealthfolio-connect/components/sync-button";
import { useShowConnectAccountLink } from "@/features/wealthfolio-connect/hooks/use-show-connect-account-link";
import { connectPagePath } from "@/features/wealthfolio-connect/lib/connect-url";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { usePortfolios } from "@/hooks/use-portfolios";
import { useIsCompactTableViewport, useIsMobileViewport } from "@/hooks/use-platform";
import { getActivityRestrictionLevel } from "@/lib/activity-restrictions";
import { ActivityType } from "@/lib/constants";
import { debounce } from "@/lib/debounce";
import { QueryKeys } from "@/lib/query-keys";
import { Account, AccountScope, ActivityDetails } from "@/lib/types";
import { AlternativeAssetQuickAddModal } from "@/pages/asset/alternative-assets";
import { useAssets } from "@/pages/asset/hooks/use-assets";
import { useQuery } from "@tanstack/react-query";
import type { SortingState } from "@tanstack/react-table";
import { Button, Icons, Page, PageContent, PageHeader, buttonVariants } from "@wealthfolio/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DateRange } from "react-day-picker";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { ActivityDataGrid } from "./components/activity-data-grid/activity-data-grid";
import { ActivityDeleteModal } from "./components/activity-delete-modal";
import { ActivityForm } from "./components/activity-form";
import { ActivityMobileControls } from "./components/activity-mobile-controls";
import {
  spansAccounts,
  useActivityListDisplay,
  type ActivityListDisplay,
} from "./hooks/use-activity-list-display";
import { ActivityPagination } from "./components/activity-pagination";
import ActivityTable from "./components/activity-table/activity-table";
import ActivityTableMobile from "./components/activity-table/activity-table-mobile";
import { ActivityViewControls, type ActivityViewMode } from "./components/activity-view-controls";
import { NeedsReviewBanner } from "./components/needs-review-banner";
import { SuppressedActivitiesCard } from "./components/suppressed-activities-card";
import { BulkHoldingsModal } from "./components/forms/bulk-holdings-modal";
import { MobileActivityForm } from "./components/mobile-forms/mobile-activity-form";
import { TransferMatchDialog } from "./components/transfer-match-dialog";
import { useActivityActionDialogs } from "./hooks/use-activity-action-dialogs";
import { isConversionActivity } from "./utils/conversion-counterpart";
import { useActivitySelection } from "./hooks/use-activity-selection";
import { useActivitySearch, type ActivityStatusFilter } from "./hooks/use-activity-search";
import {
  ACTIVITY_DATE_RANGE_KEY,
  fromDateRange,
  toDateRange,
  type ActivityDateRangeFilter,
} from "./utils/date-range-filter";
import { buildSymbolFilterOptions, keepListedAssetIds } from "./utils/symbol-filter";
import {
  clearActivityUrlFilters,
  resolveActivityTabFromUrlFilters,
  resolveActivityUrlFilters,
} from "./utils/url-filters";

interface InvestmentFilterOverrides {
  accountScope?: AccountScope;
  statusFilter?: ActivityStatusFilter;
  activityTypes?: ActivityType[];
  instrumentTypes?: string[];
  assetIds?: string[];
  dateRange?: ActivityDateRangeFilter;
  searchQuery?: string;
}

const ALL_ACCOUNT_SCOPE: AccountScope = { type: "all" };
const EMPTY_ACTIVITY_TYPES: ActivityType[] = [];
const EMPTY_INSTRUMENT_TYPES: string[] = [];
const EMPTY_ASSET_IDS: string[] = [];

/** A row a broker feed owns, and therefore one a re-sync would bring back. */
function isBrokerSyncedActivity(activity?: Partial<ActivityDetails> | null): boolean {
  const source = activity?.sourceSystem?.trim().toUpperCase();
  return !!source && source !== "MANUAL" && source !== "CSV";
}

interface ActivityPageProps {
  initialAction?: "transfer-holdings";
}

const ActivityPage = ({ initialAction }: ActivityPageProps) => {
  const { t } = useTranslation();
  const [showBulkHoldingsForm, setShowBulkHoldingsForm] = useState(
    initialAction === "transfer-holdings",
  );
  const [showAlternativeAssetModal, setShowAlternativeAssetModal] = useState(false);
  const [transferMatchDialog, setTransferMatchDialog] = useState<{
    open: boolean;
    mode: "link" | "unlink";
    activity: ActivityDetails | null;
  }>({ open: false, mode: "link", activity: null });
  const [showActionPalette, setShowActionPalette] = useState(false);
  const [showSpendingActionPalette, setShowSpendingActionPalette] = useState(false);
  const isMobileViewport = useIsMobileViewport();
  const isCompactTableViewport = useIsCompactTableViewport();
  const {
    selectedActivity,
    formOpen: showForm,
    deleteDialogOpen: showDeleteAlert,
    isDeleting,
    openForm: handleEdit,
    closeForm: handleFormClose,
    requestDelete: handleDelete,
    cancelDelete: handleDeleteCancel,
    confirmDelete: handleDeleteConfirm,
    duplicateActivity: handleDuplicate,
  } = useActivityActionDialogs();
  const navigate = useNavigate();
  const closeBulkHoldings = () => {
    setShowBulkHoldingsForm(false);
    if (initialAction === "transfer-holdings") {
      navigate("/activities", { replace: true });
    }
  };
  const showConnectAccountLink = useShowConnectAccountLink();
  const [searchParams, setSearchParams] = useSearchParams();
  const activityUrlFilterKey = searchParams.toString();
  const activityUrlFilters = useMemo(
    () => resolveActivityUrlFilters(new URLSearchParams(activityUrlFilterKey)),
    [activityUrlFilterKey],
  );

  // Filter and search state
  const [persistedAccountScope, setPersistedAccountScope] = usePersistentState<AccountScope>(
    "activity-filter-scope",
    { type: "all" },
  );
  const { data: portfolios = [] } = usePortfolios();
  const [selectedActivityTypes, setSelectedActivityTypes] = usePersistentState<ActivityType[]>(
    "activity-filter-types",
    [],
  );
  const [selectedInstrumentTypes, setSelectedInstrumentTypes] = usePersistentState<string[]>(
    "activity-filter-instrument-types",
    [],
  );
  const [selectedAssetIds, setSelectedAssetIds] = usePersistentState<string[]>(
    "activity-filter-assets",
    [],
  );
  const { assets, isSuccess: areAssetsLoaded } = useAssets();
  const symbolOptions = useMemo(() => buildSymbolFilterOptions(assets), [assets]);
  const [persistedStatusFilter, setPersistedStatusFilter] =
    usePersistentState<ActivityStatusFilter>("activity-filter-status", "all");
  const [selectedDateRange, setSelectedDateRange] = usePersistentState<ActivityDateRangeFilter>(
    ACTIVITY_DATE_RANGE_KEY,
    {},
  );
  const [searchInput, setSearchInput] = usePersistentState<string>("activity-filter-search", "");
  const [searchQuery, setSearchQuery] = useState(searchInput);
  const [viewMode, setViewMode] = usePersistentState<ActivityViewMode>(
    "activity-view-mode",
    "table",
  );
  const [sorting, setSorting] = usePersistentState<SortingState>("activity-filter-sorting", [
    { id: "date", desc: true },
  ]);
  const [isCompactView, setIsCompactView] = usePersistentState(
    "activity-mobile-view-compact",
    true,
  );
  const [listDisplay, setListDisplay] = useActivityListDisplay();
  // Pagination state for datagrid view
  const [pageIndex, setPageIndex] = usePersistentState("activity-datagrid-page-index", 0);
  const [pageSize, setPageSize] = usePersistentState("activity-datagrid-page-size", 50);

  const {
    isEnabled: isSpendingEnabled,
    accountIds: spendingAccountIds,
    isLoading: isSpendingSettingsLoading,
  } = useSpendingSettings();

  const hasActivityUrlFilters =
    searchParams.has("account") ||
    searchParams.has("needsReview") ||
    searchParams.has("types") ||
    searchParams.has("from") ||
    searchParams.has("to") ||
    searchParams.has("q") ||
    searchParams.has("activity") ||
    searchParams.has("healthContext");
  const isHealthActivityDeepLink = activityUrlFilters.healthContext === "activity";
  const accountScope =
    activityUrlFilters.accountScope ??
    (hasActivityUrlFilters ? ALL_ACCOUNT_SCOPE : persistedAccountScope);
  const statusFilter =
    activityUrlFilters.statusFilter ?? (hasActivityUrlFilters ? "all" : persistedStatusFilter);
  // Health Center deeplinks can scope the list to specific activity types / a date
  // window (e.g. transfers around an incomplete-transfer issue). URL wins over persisted.
  const urlActivityTypes = activityUrlFilters.activityTypes;
  const effectiveActivityTypes =
    urlActivityTypes ?? (hasActivityUrlFilters ? EMPTY_ACTIVITY_TYPES : selectedActivityTypes);
  const urlDateFrom = activityUrlFilters.dateFrom;
  const urlDateTo = activityUrlFilters.dateTo;
  const effectiveDateFrom =
    urlDateFrom ?? (hasActivityUrlFilters ? undefined : selectedDateRange.from);
  const effectiveDateTo = urlDateTo ?? (hasActivityUrlFilters ? undefined : selectedDateRange.to);
  const urlSearchQuery = activityUrlFilters.searchQuery;
  const effectiveSearchQuery = urlSearchQuery ?? (hasActivityUrlFilters ? "" : searchQuery);
  const displayedSearchInput = urlSearchQuery ?? (hasActivityUrlFilters ? "" : searchInput);
  const effectiveInstrumentTypes = useMemo(
    () => (hasActivityUrlFilters ? EMPTY_INSTRUMENT_TYPES : selectedInstrumentTypes),
    [hasActivityUrlFilters, selectedInstrumentTypes],
  );
  const effectiveAssetIds = useMemo(() => {
    if (hasActivityUrlFilters) return EMPTY_ASSET_IDS;
    return areAssetsLoaded ? keepListedAssetIds(selectedAssetIds, symbolOptions) : selectedAssetIds;
  }, [areAssetsLoaded, hasActivityUrlFilters, selectedAssetIds, symbolOptions]);
  const effectiveDateRange = useMemo(
    () => toDateRange({ from: effectiveDateFrom, to: effectiveDateTo }),
    [effectiveDateFrom, effectiveDateTo],
  );

  const clearActivityUrlFilterParams = useCallback(() => {
    setSearchParams(
      (prev) => {
        const next = clearActivityUrlFilters(prev);
        return next.toString() === prev.toString() ? prev : next;
      },
      { replace: true },
    );
  }, [setSearchParams]);

  const materializeInvestmentFilters = useCallback(
    (overrides: InvestmentFilterOverrides = {}) => {
      setPersistedAccountScope(overrides.accountScope ?? accountScope);
      setPersistedStatusFilter(overrides.statusFilter ?? statusFilter);
      setSelectedActivityTypes(overrides.activityTypes ?? effectiveActivityTypes);
      setSelectedInstrumentTypes(overrides.instrumentTypes ?? effectiveInstrumentTypes);
      setSelectedAssetIds(overrides.assetIds ?? effectiveAssetIds);
      setSelectedDateRange(overrides.dateRange ?? { from: effectiveDateFrom, to: effectiveDateTo });

      const nextSearchQuery = overrides.searchQuery ?? displayedSearchInput;
      setSearchInput(nextSearchQuery);
      setSearchQuery(nextSearchQuery);

      if (hasActivityUrlFilters) {
        clearActivityUrlFilterParams();
      }
    },
    [
      accountScope,
      clearActivityUrlFilterParams,
      displayedSearchInput,
      effectiveActivityTypes,
      effectiveAssetIds,
      effectiveDateFrom,
      effectiveDateTo,
      effectiveInstrumentTypes,
      hasActivityUrlFilters,
      setPersistedAccountScope,
      setPersistedStatusFilter,
      setSearchInput,
      setSelectedActivityTypes,
      setSelectedAssetIds,
      setSelectedDateRange,
      setSelectedInstrumentTypes,
      statusFilter,
    ],
  );

  const setAccountScope = useCallback(
    (scope: AccountScope) => {
      materializeInvestmentFilters({ accountScope: scope });
    },
    [materializeInvestmentFilters],
  );

  const setStatusFilter = useCallback(
    (status: ActivityStatusFilter) => {
      materializeInvestmentFilters({ statusFilter: status });
    },
    [materializeInvestmentFilters],
  );

  const handleReviewActivities = useCallback(() => {
    setViewMode("datagrid");
    setStatusFilter("pending");
  }, [setStatusFilter, setViewMode]);

  const setInvestmentDateRange = useCallback(
    (range: DateRange | undefined) => {
      materializeInvestmentFilters({ dateRange: fromDateRange(range) });
    },
    [materializeInvestmentFilters],
  );

  const setInvestmentActivityTypes = useCallback(
    (types: ActivityType[]) => {
      materializeInvestmentFilters({ activityTypes: types });
    },
    [materializeInvestmentFilters],
  );

  const setInvestmentInstrumentTypes = useCallback(
    (types: string[]) => {
      materializeInvestmentFilters({ instrumentTypes: types });
    },
    [materializeInvestmentFilters],
  );

  const setInvestmentAssetIds = useCallback(
    (assetIds: string[]) => {
      materializeInvestmentFilters({ assetIds });
    },
    [materializeInvestmentFilters],
  );

  // handle filter changes in mobile form
  const setMobileFilters = useCallback(
    (next: {
      activityTypes: ActivityType[];
      dateRange: DateRange | undefined;
      accountScope: AccountScope;
      statusFilter: ActivityStatusFilter;
      instrumentTypes: string[];
      assetIds: string[];
    }) => {
      materializeInvestmentFilters({
        accountScope: next.accountScope,
        activityTypes: next.activityTypes,
        dateRange: fromDateRange(next.dateRange),
        statusFilter: next.statusFilter,
        instrumentTypes: next.instrumentTypes,
        assetIds: next.assetIds,
      });
    },
    [materializeInvestmentFilters],
  );

  // Coerce "spending" URL state back to investments when the module is disabled.
  const urlTab = searchParams.get("tab");
  useEffect(() => {
    if (urlTab === "spending" && !isSpendingSettingsLoading && !isSpendingEnabled) {
      const next = new URLSearchParams(searchParams);
      next.delete("tab");
      setSearchParams(next, { replace: true });
    }
  }, [urlTab, isSpendingSettingsLoading, isSpendingEnabled, searchParams, setSearchParams]);

  useEffect(() => {
    if (!isSpendingEnabled || isSpendingSettingsLoading) return;

    const targetTab = resolveActivityTabFromUrlFilters(searchParams, spendingAccountIds);
    if (!targetTab || urlTab === targetTab) return;

    setSearchParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        next.set("tab", targetTab);
        return next;
      },
      { replace: true },
    );
  }, [
    isSpendingEnabled,
    isSpendingSettingsLoading,
    searchParams,
    setSearchParams,
    spendingAccountIds,
    urlTab,
  ]);

  const spendingTabRef = useRef<SpendingTransactionsTabHandle | null>(null);

  // Debounced search handler
  const debouncedUpdateSearch = useMemo(
    () =>
      debounce((value: string) => {
        setSearchQuery(value);
      }, 500),
    [],
  );

  const handleSearchChange = useCallback(
    (value: string) => {
      setSearchInput(value);
      if (hasActivityUrlFilters) {
        materializeInvestmentFilters({ searchQuery: value });
        return;
      }
      debouncedUpdateSearch(value);
    },
    [debouncedUpdateSearch, hasActivityUrlFilters, materializeInvestmentFilters, setSearchInput],
  );

  const { data: accounts = [] } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS],
    queryFn: () => getAccounts(),
  });
  const isDatagridView = viewMode === "datagrid";
  const shouldUseDatagridView = isDatagridView && !isCompactTableViewport;

  // Resolve the typed scope to a flat account ID list for the activity search.
  const effectiveAccountIds = useMemo<string[] | undefined>(() => {
    if (accountScope.type === "account") return [accountScope.accountId];
    if (accountScope.type === "accounts") return accountScope.accountIds;
    if (accountScope.type === "portfolio") {
      return portfolios.find((p) => p.id === accountScope.portfolioId)?.accountIds ?? [];
    }
    return undefined; // "all" → no filter
  }, [accountScope, portfolios]);

  // Accounts opted into the Spending module are shown on the Spending tab; the
  // Investments tab must exclude them so cash/credit-card activity doesn't double-up.
  const investmentAccounts = useMemo(() => {
    if (!isSpendingEnabled || spendingAccountIds.length === 0) return accounts;
    const excluded = new Set(spendingAccountIds);
    return accounts.filter((a) => !excluded.has(a.id));
  }, [accounts, spendingAccountIds, isSpendingEnabled]);

  // Each account's type, so a row menu can offer a card's own actions.
  const accountTypeById = useMemo(
    () => new Map(accounts.map((account) => [account.id, account.accountType])),
    [accounts],
  );

  const investmentAccountIds = useMemo(
    () => investmentAccounts.map((a) => a.id),
    [investmentAccounts],
  );

  const activityFormAccounts = useMemo(() => {
    const source = isSpendingEnabled ? investmentAccounts : accounts;
    const selectedAccount = selectedActivity?.accountId
      ? accounts.find((account) => account.id === selectedActivity.accountId)
      : undefined;
    const list =
      selectedAccount && !source.some((account) => account.id === selectedAccount.id)
        ? [...source, selectedAccount]
        : source;

    return list
      .filter((acc: Account) => !acc.isArchived || acc.id === selectedActivity?.accountId)
      .map((account: Account) => ({
        value: account.id,
        label: account.name,
        currency: account.currency,
        accountType: account.accountType,
        platformId: account.platformId,
        group: account.group,
        restrictionLevel: getActivityRestrictionLevel(account),
      }));
  }, [accounts, investmentAccounts, isSpendingEnabled, selectedActivity?.accountId]);

  // Transfers move money between ANY accounts, including spending/saving cash
  // accounts that the Spending split otherwise hides from the Investments view.
  // The Transfer form's From/To selectors use this full active-account list so
  // that bridge (e.g. brokerage ↔ savings) can be recorded.
  const transferFormAccounts = useMemo(
    () =>
      accounts
        .filter((acc: Account) => !acc.isArchived)
        .map((account: Account) => ({
          value: account.id,
          label: account.name,
          currency: account.currency,
          accountType: account.accountType,
          platformId: account.platformId,
          group: account.group,
          restrictionLevel: getActivityRestrictionLevel(account),
        })),
    [accounts],
  );

  // Intersect main's scope-resolved IDs with the spending-excluded set so the
  // Investments tab respects both the typed AccountScope (main's
  // portfolio-filters work) AND the spending opt-in partitioning (this
  // branch's work). Empty effectiveAccountIds means "all" — collapses to
  // the investment-only set.
  const effectiveInvestmentAccountIds = useMemo(() => {
    // Review is a cross-cutting data-quality workflow. Spending-enabled
    // accounts normally stay on the Spending tab, but hiding their flagged
    // activity rows here would make migration review impossible.
    if (statusFilter === "pending") return effectiveAccountIds;
    if (!isSpendingEnabled || spendingAccountIds.length === 0) return effectiveAccountIds;
    if (!effectiveAccountIds || effectiveAccountIds.length === 0) return investmentAccountIds;
    const allowed = new Set(investmentAccountIds);
    return effectiveAccountIds.filter((id) => allowed.has(id));
  }, [
    effectiveAccountIds,
    investmentAccountIds,
    isSpendingEnabled,
    spendingAccountIds,
    statusFilter,
  ]);

  // A health-check deep-link (?activity=<id>) pins the list to one transaction,
  // filtered server-side so it's found regardless of paging.
  const activityIdFilter = activityUrlFilters.activityId
    ? [activityUrlFilters.activityId]
    : undefined;

  // The table and cards head each day with its date while the list runs in
  // date order; any other sort shows the plain list.
  const isDateOrder = (sorting[0]?.id ?? "date") === "date";
  // A list of one account in date order can show that account's cash: after
  // each row for a cash or credit-card account, at the end of each day for
  // the others. Several accounts have no single cash figure.
  const showsCashBalances = isDateOrder && effectiveInvestmentAccountIds?.length === 1;

  // Infinite scroll search for table view
  const infiniteSearch = useActivitySearch({
    mode: "infinite",
    filters: {
      accountIds: effectiveInvestmentAccountIds,
      activityTypes: effectiveActivityTypes,
      instrumentTypes: effectiveInstrumentTypes,
      assetIds: effectiveAssetIds,
      status: statusFilter,
      dateFrom: effectiveDateFrom,
      dateTo: effectiveDateTo,
      activityIds: activityIdFilter,
    },
    searchQuery: effectiveSearchQuery,
    sorting,
    includeCashBalances: showsCashBalances,
  });

  // Paginated search for datagrid view
  const paginatedSearch = useActivitySearch({
    mode: "paginated",
    filters: {
      accountIds: effectiveInvestmentAccountIds,
      activityTypes: effectiveActivityTypes,
      instrumentTypes: effectiveInstrumentTypes,
      assetIds: effectiveAssetIds,
      status: statusFilter,
      dateFrom: effectiveDateFrom,
      dateTo: effectiveDateTo,
      activityIds: activityIdFilter,
    },
    searchQuery: effectiveSearchQuery,
    sorting,
    pageIndex,
    pageSize,
  });

  // Reset page index when filters or search change (only for datagrid)
  useEffect(() => {
    if (isDatagridView) {
      setPageIndex(0);
    }
  }, [
    effectiveInvestmentAccountIds,
    isDatagridView,
    effectiveActivityTypes,
    effectiveInstrumentTypes,
    effectiveAssetIds,
    statusFilter,
    effectiveDateFrom,
    effectiveDateTo,
    effectiveSearchQuery,
    setPageIndex,
    sorting,
  ]);

  // Use appropriate data based on view mode. The ?activity=<id> deep-link is
  // applied server-side via the activityIds filter, so no client-side narrowing.
  const tableActivities = infiniteSearch.data;
  const selection = useActivitySelection(tableActivities);
  const [confirmsBulkDelete, setConfirmsBulkDelete] = useState(false);
  const displayOption = (id: keyof ActivityListDisplay, label: string) => ({
    id,
    label,
    checked: listDisplay[id],
    onChange: (checked: boolean) => setListDisplay((prev) => ({ ...prev, [id]: checked })),
  });
  // Account is offered only while the list has several to tell apart.
  const displayOptions = [
    ...(spansAccounts(tableActivities) ? [displayOption("account", t("common:account"))] : []),
    displayOption("price", t("activity:field_price")),
  ];
  const datagridActivities = paginatedSearch.data;
  const totalFetched = tableActivities.length;
  const totalRowCount = shouldUseDatagridView
    ? paginatedSearch.totalRowCount
    : infiniteSearch.totalRowCount;

  const handleLinkTransfer = useCallback((activity: ActivityDetails) => {
    setTransferMatchDialog({ open: true, mode: "link", activity });
  }, []);

  const handleUnlinkTransfer = useCallback((activity: ActivityDetails) => {
    setTransferMatchDialog({ open: true, mode: "unlink", activity });
  }, []);

  const investmentsFiltersActive =
    accountScope.type !== "all" ||
    effectiveActivityTypes.length > 0 ||
    effectiveInstrumentTypes.length > 0 ||
    effectiveAssetIds.length > 0 ||
    statusFilter !== "all" ||
    !!effectiveDateFrom ||
    !!effectiveDateTo ||
    displayedSearchInput.trim().length > 0;

  const clearInvestmentsFilters = useCallback(() => {
    debouncedUpdateSearch.cancel();
    setPersistedAccountScope({ type: "all" });
    setSelectedActivityTypes([]);
    setSelectedInstrumentTypes([]);
    setSelectedAssetIds([]);
    setPersistedStatusFilter("all");
    setSelectedDateRange({});
    setSearchInput("");
    setSearchQuery("");
    clearActivityUrlFilterParams();
  }, [
    clearActivityUrlFilterParams,
    debouncedUpdateSearch,
    setPersistedAccountScope,
    setSelectedActivityTypes,
    setSelectedInstrumentTypes,
    setSelectedAssetIds,
    setPersistedStatusFilter,
    setSelectedDateRange,
    setSearchInput,
  ]);

  const actionPaletteGroups: ActionPaletteGroup[] = useMemo(
    () => [
      {
        items: [
          {
            icon: Icons.Activity,
            label: t("activity:add_transaction"),
            testId: "add-transaction-action",
            onClick: () => handleEdit(undefined),
          },
          {
            icon: Icons.UploadSimple,
            label: t("activity:page.import_from_csv"),
            testId: "import-activities-action",
            onClick: () => navigate("/import"),
          },
          {
            icon: Icons.Holdings,
            label: t("activity:page.transfer_holdings"),
            testId: "transfer-holdings-action",
            onClick: () => setShowBulkHoldingsForm(true),
          },
          {
            icon: Icons.House,
            label: t("activity:page.add_personal_asset"),
            testId: "add-personal-asset-action",
            onClick: () => setShowAlternativeAssetModal(true),
          },
          ...(showConnectAccountLink
            ? [
                {
                  icon: Icons.CloudSync2,
                  label: t("activity:page.connect_account"),
                  testId: "connect-account-action",
                  onClick: () => navigate(connectPagePath("activities_menu")),
                },
              ]
            : []),
        ],
      },
      {
        items: [
          {
            icon: Icons.ArrowLeftRight,
            label: t("activity:transfer_review.title"),
            testId: "match-transfers-action",
            onClick: () => navigate("/activities/transfers"),
          },
        ],
      },
    ],
    [handleEdit, navigate, showConnectAccountLink, t],
  );

  const investmentActions = (
    <div className="flex flex-wrap items-center gap-2">
      <SyncButton />
      {/* Desktop action palette */}
      <div className="hidden sm:flex">
        <ActionPalette
          open={showActionPalette}
          onOpenChange={setShowActionPalette}
          groups={actionPaletteGroups}
          trigger={
            <Button data-testid="add-activities-button" size="sm">
              <Icons.Plus className="me-2 h-4 w-4" />
              {t("activity:page.add_activities")}
            </Button>
          }
        />
      </div>

      {/* Mobile add button */}
      <div className="flex items-center gap-2 sm:hidden">
        <Link
          to={"/import"}
          title={t("common:import")}
          className={buttonVariants({ variant: "outline", size: "icon" })}
        >
          <Icons.Import className="size-4" />
        </Link>
        <Button size="icon" title={t("common:add")} onClick={() => handleEdit(undefined)}>
          <Icons.Plus className="size-4" />
        </Button>
      </div>
    </div>
  );

  const spendingActionPaletteGroups: ActionPaletteGroup[] = useMemo(
    () => [
      {
        items: [
          {
            icon: Icons.Activity,
            label: t("activity:add_transaction"),
            testId: "add-transaction-action",
            onClick: () => spendingTabRef.current?.openAddForm(),
          },
          {
            icon: Icons.UploadSimple,
            label: t("activity:page.import_from_csv"),
            testId: "import-activities-action",
            onClick: () => navigate("/import"),
          },
        ],
      },
    ],
    [navigate, t],
  );

  const spendingActions = (
    <div className="flex flex-wrap items-center gap-2">
      <SyncButton />
      {/* Ask AI to categorize uncategorized transactions */}
      <Link
        to="/assistant"
        state={{ aiPrompt: "Help me categorize all my uncategorized transactions." }}
        title={t("activity:page.ask_ai_categorize")}
        aria-label={t("activity:page.ask_ai_categorize")}
        className={buttonVariants({ variant: "outline", size: "icon" })}
      >
        <Icons.Sparkles className="size-4" />
      </Link>
      {/* Desktop action palette */}
      <div className="hidden sm:flex">
        <ActionPalette
          open={showSpendingActionPalette}
          onOpenChange={setShowSpendingActionPalette}
          groups={spendingActionPaletteGroups}
          trigger={
            <Button data-testid="add-activities-button" size="sm">
              <Icons.Plus className="me-2 h-4 w-4" />
              {t("activity:page.add_activities")}
            </Button>
          }
        />
      </div>

      {/* Mobile add button */}
      <div className="flex items-center gap-2 sm:hidden">
        <Link
          to={"/import"}
          title={t("common:import")}
          className={buttonVariants({ variant: "outline", size: "icon" })}
        >
          <Icons.Import className="size-4" />
        </Link>
        <Button
          size="icon"
          title={t("common:add")}
          onClick={() => spendingTabRef.current?.openAddForm()}
        >
          <Icons.Plus className="size-4" />
        </Button>
      </div>
    </div>
  );

  const investmentContent = (
    // No clipping here: the table's card scrolls sideways itself when it is
    // too wide, a clip would cut off the card's edge and shadow, and a scroll
    // container would stop the table's sticky header pinning to the page.
    <div className="flex min-h-0 flex-1 flex-col space-y-4">
      {statusFilter !== "pending" && (
        <NeedsReviewBanner
          accountIds={effectiveInvestmentAccountIds}
          onReview={handleReviewActivities}
        />
      )}
      {isHealthActivityDeepLink && (
        <div className="border-border bg-muted/30 flex items-center justify-between gap-3 rounded-md border px-3 py-2">
          <div className="flex min-w-0 items-center gap-2">
            <Icons.Info className="text-muted-foreground h-4 w-4 shrink-0" />
            <p className="text-sm">
              {activityUrlFilters.activityId
                ? t("activity:page.health_filter_single")
                : t("activity:page.health_filter_multiple")}
            </p>
          </div>
          <Button variant="ghost" size="sm" onClick={clearActivityUrlFilterParams}>
            {t("common:clear")}
          </Button>
        </div>
      )}

      <SuppressedActivitiesCard />

      {isMobileViewport ? (
        <ActivityMobileControls
          accounts={investmentAccounts}
          portfolios={portfolios}
          searchQuery={displayedSearchInput}
          onSearchQueryChange={handleSearchChange}
          accountScope={accountScope}
          selectedActivityTypes={effectiveActivityTypes}
          statusFilter={statusFilter}
          selectedInstrumentTypes={effectiveInstrumentTypes}
          symbolOptions={symbolOptions}
          selectedAssetIds={effectiveAssetIds}
          dateRange={effectiveDateRange}
          onResetFilters={clearInvestmentsFilters}
          isCompactView={isCompactView}
          onCompactViewChange={setIsCompactView}
          displayOptions={displayOptions}
          selection={{
            active: selection.active,
            disabled: tableActivities.length === 0,
            onToggle: () => (selection.active ? selection.stop() : selection.start()),
          }}
          onFilterChange={setMobileFilters}
        />
      ) : (
        <ActivityViewControls
          accounts={investmentAccounts}
          portfolios={portfolios}
          searchQuery={displayedSearchInput}
          onSearchQueryChange={handleSearchChange}
          accountScope={accountScope}
          onAccountScopeChange={setAccountScope}
          selectedActivityTypes={effectiveActivityTypes}
          onActivityTypesChange={setInvestmentActivityTypes}
          symbolOptions={symbolOptions}
          selectedAssetIds={effectiveAssetIds}
          onAssetIdsChange={setInvestmentAssetIds}
          selectedInstrumentTypes={effectiveInstrumentTypes}
          onInstrumentTypesChange={setInvestmentInstrumentTypes}
          statusFilter={statusFilter}
          onStatusFilterChange={setStatusFilter}
          dateRange={effectiveDateRange}
          onDateRangeChange={setInvestmentDateRange}
          onResetFilters={clearInvestmentsFilters}
          viewMode={viewMode}
          onViewModeChange={setViewMode}
          totalFetched={shouldUseDatagridView ? undefined : totalFetched}
          totalRowCount={shouldUseDatagridView ? undefined : totalRowCount}
          isFetching={
            shouldUseDatagridView ? paginatedSearch.isFetching : infiniteSearch.isFetching
          }
        />
      )}

      {isCompactTableViewport ? (
        <ActivityTableMobile
          activities={tableActivities}
          isCompactView={isCompactView}
          selection={isMobileViewport ? selection : undefined}
          display={listDisplay}
          groupByDay={isDateOrder}
          handleEdit={handleEdit}
          handleDelete={handleDelete}
          onDuplicate={handleDuplicate}
          onLinkTransfer={handleLinkTransfer}
          onUnlinkTransfer={handleUnlinkTransfer}
          accountTypeById={accountTypeById}
          filtersActive={investmentsFiltersActive}
          onAdd={() => handleEdit(undefined)}
          onImport={() => navigate("/import")}
          showConnectAccountLink={showConnectAccountLink}
          onClearFilters={clearInvestmentsFilters}
          onLoadMore={infiniteSearch.fetchNextPage}
          hasNextPage={infiniteSearch.hasNextPage}
          isFetching={infiniteSearch.isFetching}
          isFetchingNextPage={infiniteSearch.isFetchingNextPage}
          hasLoadMoreError={infiniteSearch.isFetchNextPageError}
        />
      ) : shouldUseDatagridView ? (
        <ActivityDataGrid
          accounts={investmentAccounts}
          transferMatchAccounts={accounts}
          activities={datagridActivities}
          onRefetch={paginatedSearch.refetch}
          onEditActivity={handleEdit}
          sorting={sorting}
          onSortingChange={setSorting}
          pageIndex={pageIndex}
          pageSize={pageSize}
          pageCount={paginatedSearch.pageCount}
          totalRowCount={paginatedSearch.totalRowCount}
          isFetching={paginatedSearch.isFetching}
          onPageChange={setPageIndex}
          onPageSizeChange={setPageSize}
        />
      ) : (
        <ActivityTable
          activities={tableActivities}
          isLoading={infiniteSearch.isLoading}
          sorting={sorting}
          onSortingChange={setSorting}
          groupByDay={isDateOrder}
          handleEdit={handleEdit}
          handleDelete={handleDelete}
          onLinkTransfer={handleLinkTransfer}
          onUnlinkTransfer={handleUnlinkTransfer}
          accountTypeById={accountTypeById}
          filtersActive={investmentsFiltersActive}
          onAdd={() => handleEdit(undefined)}
          onImport={() => navigate("/import")}
          showConnectAccountLink={showConnectAccountLink}
          onClearFilters={clearInvestmentsFilters}
          onLoadMore={infiniteSearch.fetchNextPage}
          hasNextPage={infiniteSearch.hasNextPage}
          isFetching={infiniteSearch.isFetching}
          isFetchingNextPage={infiniteSearch.isFetchingNextPage}
          hasLoadMoreError={infiniteSearch.isFetchNextPageError}
        />
      )}

      {!shouldUseDatagridView && (
        <ActivityPagination
          isFetching={infiniteSearch.isFetchingNextPage}
          totalFetched={totalFetched}
          totalCount={infiniteSearch.totalRowCount}
        />
      )}

      {isMobileViewport && selection.active && (
        <PhoneSelectionBar
          selectedCount={selection.selected.length}
          allSelected={selection.allSelected}
          onToggleSelectAll={selection.toggleAll}
          onDone={selection.stop}
        >
          <PhoneSelectionAction
            icon={Icons.Check}
            label={
              selection.toReview.length > 0
                ? t("activity:datagrid.approve_count", { count: selection.toReview.length })
                : t("spending:transactions.approve")
            }
            disabled={selection.toReview.length === 0 || selection.isSaving}
            onClick={() => void selection.approve()}
          />
          <PhoneSelectionAction
            icon={Icons.Trash}
            label={t("common:delete")}
            disabled={selection.selected.length === 0 || selection.isSaving}
            onClick={() => setConfirmsBulkDelete(true)}
            className="text-destructive hover:text-destructive"
          />
        </PhoneSelectionBar>
      )}
    </div>
  );

  const sharedModals = (
    <>
      {isMobileViewport ? (
        <MobileActivityForm
          key={selectedActivity?.id ?? "new"}
          accounts={activityFormAccounts}
          transferAccounts={transferFormAccounts}
          activity={selectedActivity}
          open={showForm}
          onClose={handleFormClose}
        />
      ) : (
        <ActivityForm
          accounts={activityFormAccounts}
          transferAccounts={transferFormAccounts}
          activity={selectedActivity}
          open={showForm}
          onClose={handleFormClose}
        />
      )}
      <ActivityDeleteModal
        isOpen={showDeleteAlert}
        isDeleting={isDeleting}
        linkedTransfer={!!selectedActivity?.sourceGroupId}
        conversion={isConversionActivity(selectedActivity)}
        brokerSynced={isBrokerSyncedActivity(selectedActivity)}
        onConfirm={handleDeleteConfirm}
        onCancel={handleDeleteCancel}
      />
      <DeleteTransactionsDialog
        open={confirmsBulkDelete}
        count={selection.selected.length}
        note={
          selection.selected.some((activity) => activity.sourceGroupId)
            ? t("activity:delete_modal.selection_linked_desc")
            : undefined
        }
        restoreNote={
          selection.selected.some(isBrokerSyncedActivity)
            ? t("activity:delete_modal.selection_broker_desc")
            : undefined
        }
        isPending={selection.isSaving}
        onConfirm={() => void selection.remove().then(() => setConfirmsBulkDelete(false))}
        onCancel={() => setConfirmsBulkDelete(false)}
      />
      <BulkHoldingsModal
        open={showBulkHoldingsForm}
        onClose={closeBulkHoldings}
        onSuccess={closeBulkHoldings}
      />
      <AlternativeAssetQuickAddModal
        open={showAlternativeAssetModal}
        onOpenChange={setShowAlternativeAssetModal}
      />
      <TransferMatchDialog
        open={transferMatchDialog.open}
        mode={transferMatchDialog.mode}
        sourceActivity={transferMatchDialog.activity}
        accounts={accounts}
        onOpenChange={(open) =>
          setTransferMatchDialog((prev) => ({
            ...prev,
            open,
            activity: open ? prev.activity : null,
          }))
        }
        onComplete={infiniteSearch.refetch}
      />
    </>
  );

  // When spending is disabled, keep the classic Activity page header — no pills.
  if (!isSpendingEnabled) {
    return (
      <Page>
        <PageHeader actions={investmentActions} />
        <PageContent className="pb-2 md:pb-4 lg:pb-5">{investmentContent}</PageContent>
        {sharedModals}
      </Page>
    );
  }

  const views: SwipablePageView[] = [
    {
      value: "investments",
      label: t("activity:page.investments"),
      icon: Icons.TrendingUp,
      content: investmentContent,
      actions: investmentActions,
    },
    {
      value: "spending",
      label: t("activity:page.spending"),
      icon: Icons.Wallet,
      content: <SpendingTransactionsTab ref={spendingTabRef} />,
      actions: spendingActions,
    },
  ];

  return (
    <>
      <SwipablePage
        views={views}
        defaultView="investments"
        persistKey="activity-page-tab"
        desktopContentClassName="overflow-y-visible"
      />
      {sharedModals}
    </>
  );
};

export default ActivityPage;
