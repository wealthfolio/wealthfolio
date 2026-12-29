import { isValuationComplete } from "@/lib/valuation";
import { parseLocalDate } from "@/lib/utils";
import {
  SpendingTransactionsTab,
  type SpendingTransactionsTabHandle,
} from "@/features/spending/components/spending-transactions-tab";
import { useSpendingSettings } from "@/features/spending/hooks/use-spending-settings";
import {
  getActivityTypesForAccount,
  isSpendingAccountType,
} from "@/features/spending/lib/constants";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { getContributionLimit, getSnapshots, searchActivities } from "@/adapters";
import { HistoryChart } from "@/components/history-chart";
import { ReturnPercent } from "@/components/return-percent";
import { activityMarkerLabel, activityMarkerTone } from "@/pages/asset/asset-history-markers";
import type { ActivityDetails } from "@/lib/types";
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  GainAmount,
  AnimatedToggleGroup,
  IntervalSelector,
  getInitialIntervalData,
  Page,
  PageContent,
  PageHeader,
  PrivacyAmount,
  Skeleton,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  buttonVariants,
  type HistoryChartMarkerTone,
} from "@wealthfolio/ui";
import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { AccountTypeIconTile } from "@/components/account-type-icon";
import { ActionPalette, type ActionPaletteGroup } from "@/components/action-palette";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { useAccounts } from "@/hooks/use-accounts";
import { useRecalculatePortfolioMutation } from "@/hooks/use-calculate-portfolio";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { useHoldings } from "@/hooks/use-holdings";
import { useBrokerLogos } from "@/hooks/use-institutions";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import { canAddHoldings, getActivityRestrictionLevel } from "@/lib/activity-restrictions";
import {
  AccountPurpose,
  AccountType,
  ACTIVITY_TYPES,
  type ActivityType,
  accountSupportsPurpose,
  HoldingType,
  isLiabilityAccountType,
} from "@/lib/constants";
import { isAccountPerformancePending } from "@/lib/backend-error";
import { isNegativeCashAmount } from "@/lib/currency-decimals";
import { accountAllTimeGain, performancePeriodPnl } from "@/lib/performance";
import { getPerformanceDateRangeForRequest } from "@/lib/performance-date-range";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import {
  Account,
  AccountValuation,
  ContributionLimit,
  SnapshotInfo,
  TimePeriod,
  TrackedItem,
} from "@/lib/types";
import { getAccountTypeIcon } from "@/lib/account-type-icons";
import { cn } from "@/lib/utils";
import { ActivityDateSheet } from "@/pages/activity/components/activity-date-sheet";
import { ActivityDeleteModal } from "@/pages/activity/components/activity-delete-modal";
import { ActivityForm, type AccountSelectOption } from "@/pages/activity/components/activity-form";
import { ActivityPagination } from "@/pages/activity/components/activity-pagination";
import ActivityTable from "@/pages/activity/components/activity-table/activity-table";
import ActivityTableMobile from "@/pages/activity/components/activity-table/activity-table-mobile";
import { BulkHoldingsModal } from "@/pages/activity/components/forms/bulk-holdings-modal";
import { MobileActivityForm } from "@/pages/activity/components/mobile-forms/mobile-activity-form";
import { useActivityActionDialogs } from "@/pages/activity/hooks/use-activity-action-dialogs";
import { useActivityListDisplay } from "@/pages/activity/hooks/use-activity-list-display";
import { isConversionActivity } from "@/pages/activity/utils/conversion-counterpart";
import { useActivitySearch } from "@/pages/activity/hooks/use-activity-search";
import { PortfolioUpdateTrigger } from "@/pages/dashboard/portfolio-update-trigger";
import { HoldingsEditMode } from "@/pages/holdings/components/holdings-edit-mode";
import { usePerformanceSummary } from "@/pages/performance/hooks/use-performance-summary";
import { useCalculatePerformanceHistory } from "@/pages/performance/hooks/use-performance-data";
import { useQuery } from "@tanstack/react-query";
import type { SortingState } from "@tanstack/react-table";
import { Icons } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@wealthfolio/ui/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@wealthfolio/ui/components/ui/popover";
import { ScrollArea } from "@wealthfolio/ui/components/ui/scroll-area";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from "@wealthfolio/ui/components/ui/sheet";
import { format } from "date-fns";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { AccountEditModal } from "@/pages/settings/accounts/components/account-edit-modal";
import { ArchiveAccountDialog } from "@/pages/settings/accounts/components/archive-account-dialog";
import { useAccountMutations } from "@/pages/settings/accounts/components/use-account-mutations";
import { isContributionLimitCurrent } from "@/pages/settings/contribution-limits/contribution-limit-dates";
import { AccountContributionLimit } from "./account-contribution-limit";
import { AccountHeaderDetails } from "./account-header-details";
import AccountHoldings from "./account-holdings";
import AccountMetrics from "./account-metrics";
import {
  buildCashAuditReviewTarget,
  getCurrentNegativeCashRun,
  offsetDateKey,
  toDateKey,
} from "./cash-audit";
import AccountSnapshotHistory from "./account-snapshot-history";
import { CreditCardOverview } from "./credit-card-overview";

interface HistoryChartData {
  date: string;
  totalValue: number;
  netContribution: number;
  currency: string;
}

type AccountDetailTab = "holdings" | "activities" | "snapshots";

function parseAccountDetailTab(value: string | null): AccountDetailTab {
  return value === "activities" || value === "snapshots" ? value : "holdings";
}

// Define the initial interval code (consistent with other pages)
const INITIAL_INTERVAL_CODE: TimePeriod = "3M";
const CASH_AUDIT_ACTIVITY_PAGE_SIZE = 500;
const EMPTY_ACCOUNT_IDS: string[] = [];
const EMPTY_ACTIVITY_TYPES: ActivityType[] = [];

async function getCashAuditActivities(
  accountId: string,
  dateFrom: string | undefined,
  dateTo: string,
): Promise<ActivityDetails[]> {
  const activities: ActivityDetails[] = [];
  let page = 0;
  let totalRowCount = Number.POSITIVE_INFINITY;

  while (activities.length < totalRowCount) {
    const response = await searchActivities(
      page,
      CASH_AUDIT_ACTIVITY_PAGE_SIZE,
      { accountIds: [accountId], dateFrom, dateTo },
      "",
      { id: "date", desc: false },
    );

    activities.push(...response.data);
    totalRowCount = response.meta.totalRowCount;

    if (response.data.length < CASH_AUDIT_ACTIVITY_PAGE_SIZE) break;
    page += 1;
  }

  return activities;
}

const AccountPage = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const appTimezone = settings?.timezone?.trim() || undefined;
  const { id = "" } = useParams<{ id: string }>();
  const [searchParams, setSearchParams] = useSearchParams();
  const invalidSnapshotDate = searchParams.get("snapshotDate")?.trim() || undefined;
  const invalidSnapshotId = searchParams.get("snapshotId")?.trim() || undefined;
  const isInvalidSnapshotContext =
    searchParams.get("healthContext") === "invalidSnapshot" &&
    (!!invalidSnapshotId || !!invalidSnapshotDate);
  const requestedAccountDetailTab = parseAccountDetailTab(searchParams.get("tab"));
  const navigate = useNavigate();
  const goBack = useBackNavigation();
  const isMobile = useIsMobileViewport();
  const [activityListDisplay] = useActivityListDisplay();
  const [selectedIntervalCode, setSelectedIntervalCode] =
    useState<TimePeriod>(INITIAL_INTERVAL_CODE);
  const todayISO = formatZonedDateKey(new Date(), appTimezone);
  const today = useMemo(() => parseLocalDate(todayISO), [todayISO]);
  const dateRange = useMemo(
    () => getInitialIntervalData(selectedIntervalCode, today).range,
    [selectedIntervalCode, today],
  );
  const [desktopSelectorOpen, setDesktopSelectorOpen] = useState(false);
  const [mobileSelectorOpen, setMobileSelectorOpen] = useState(false);
  const [actionPaletteOpen, setActionPaletteOpen] = useState(false);
  const [isEditingAccount, setIsEditingAccount] = useState(false);
  const [isArchivingAccount, setIsArchivingAccount] = useState(false);
  const { updateAccountMutation } = useAccountMutations({});
  const [isEditingHoldings, setIsEditingHoldings] = useState(false);
  const [showSnapshotMarkers, setShowSnapshotMarkers] = useState(false);
  const [editingSnapshotDate, setEditingSnapshotDate] = useState<string | null>(null);
  const [selectedActivityDate, setSelectedActivityDate] = useState<string | null>(null);
  const [isActivitySheetOpen, setIsActivitySheetOpen] = useState(false);
  const [showBulkHoldingsForm, setShowBulkHoldingsForm] = useState(false);
  const [accountActivitiesSorting, setAccountActivitiesSorting] = useState<SortingState>([
    { id: "date", desc: true },
  ]);
  const {
    selectedActivity,
    formOpen: activityFormOpen,
    deleteDialogOpen: showActivityDeleteAlert,
    isDeleting: isActivityDeleting,
    openForm: handleActivityEdit,
    closeForm: handleActivityFormClose,
    requestDelete: handleActivityDelete,
    cancelDelete: handleActivityDeleteCancel,
    confirmDelete: handleActivityDeleteConfirm,
    duplicateActivity: handleActivityDuplicate,
  } = useActivityActionDialogs();

  const recalculatePortfolioMutation = useRecalculatePortfolioMutation();
  // Hidden accounts stay reachable by URL and keep their activities editable here,
  // so the page works from every non-archived account; only the switcher hides them.
  const { accounts, isLoading: isAccountsLoading } = useAccounts({ filterActive: false });
  const account = useMemo(() => accounts.find((acc) => acc.id === id), [accounts, id]);
  const brokerLogos = useBrokerLogos();
  // Interest on a credit card is a charge, not income.
  const accountTypeById = useMemo(
    () => new Map(accounts.map((acc) => [acc.id, acc.accountType])),
    [accounts],
  );
  const isLiabilityAccount = isLiabilityAccountType(account?.accountType);
  const isCashOnlyAccount = account?.accountType === AccountType.CASH || isLiabilityAccount;
  const supportsPerformance = accountSupportsPurpose(account, AccountPurpose.PERFORMANCE);
  const supportsContributionLimits = accountSupportsPurpose(
    account,
    AccountPurpose.CONTRIBUTION_LIMITS,
  );

  const { data: contributionLimits, isLoading: isContributionLimitsLoading } = useQuery<
    ContributionLimit[],
    Error
  >({
    queryKey: [QueryKeys.CONTRIBUTION_LIMITS],
    queryFn: getContributionLimit,
    enabled: supportsContributionLimits,
  });

  // Match the deposit service's UTC fallback when the setting is unset.
  const contributionTimezone = appTimezone ?? "UTC";
  const contributionToday = formatZonedDateKey(new Date(), contributionTimezone);
  const currentContributionLimit = contributionLimits?.find(
    (limit) =>
      limit.accountIds?.includes(id) &&
      isContributionLimitCurrent(limit, contributionToday, contributionTimezone),
  );
  const showContributionLimitCard =
    supportsContributionLimits && (isContributionLimitsLoading || !!currentContributionLimit);

  // Check if this account is in HOLDINGS tracking mode
  const isHoldingsMode = useMemo(() => {
    if (!account) return false;
    return account.trackingMode === "HOLDINGS";
  }, [account]);

  // The list heads each day with its date while it runs in date order. Then it
  // also shows the account's cash: a cash or credit-card account reads like a
  // statement, with the balance after each row; the others close each day with
  // their cash. Holdings-tracked accounts enter their cash rather than derive it.
  const isActivitiesDateOrder = (accountActivitiesSorting[0]?.id ?? "date") === "date";
  const showsCashBalances = !isHoldingsMode && isActivitiesDateOrder;

  // Check if user can directly edit holdings (manual HOLDINGS-mode accounts only)
  const canEditHoldingsDirectly = useMemo(() => {
    return canAddHoldings(account);
  }, [account]);

  const { holdings, isLoading: isHoldingsLoading } = useHoldings({
    type: "account",
    accountId: id,
  });

  // Check if account has any holdings (including cash)
  const hasHoldings = useMemo(() => {
    return holdings.length > 0;
  }, [holdings]);

  const hasNonCashHoldings = useMemo(() => {
    if (!holdings) return false;
    return holdings.some((holding) => holding.holdingType !== HoldingType.CASH);
  }, [holdings]);

  const shouldShowSnapshotHistory =
    (isHoldingsMode && hasHoldings && !isHoldingsLoading) || isInvalidSnapshotContext;

  const accountDetailTabs = useMemo(() => {
    if (!account) return [];
    const tabs: { value: AccountDetailTab; label: string }[] = [];

    if (!isCashOnlyAccount && (!shouldShowSnapshotHistory || hasNonCashHoldings)) {
      tabs.push({ value: "holdings", label: t("account:holdings") });
    }

    tabs.push({ value: "activities", label: t("common:activities") });

    if (shouldShowSnapshotHistory) {
      tabs.push({ value: "snapshots", label: t("account:snapshot.tab") });
    }

    return tabs;
  }, [account, hasNonCashHoldings, isCashOnlyAccount, shouldShowSnapshotHistory, t]);

  // When the preferred tab isn't available (e.g. no "holdings" tab on a
  // cash-only HOLDINGS-mode account), default to snapshots over activities:
  // snapshots are the primary record for holdings-tracked accounts.
  const activeAccountDetailTab = accountDetailTabs.some(
    (tab) => tab.value === requestedAccountDetailTab,
  )
    ? requestedAccountDetailTab
    : shouldShowSnapshotHistory
      ? "snapshots"
      : (accountDetailTabs[0]?.value ?? "activities");

  const clearInvalidSnapshotContext = () => {
    setSearchParams(
      (current) => {
        const next = new URLSearchParams(current);
        next.delete("snapshotDate");
        next.delete("snapshotId");
        next.delete("healthContext");
        return next;
      },
      { replace: true },
    );
  };

  const handleAccountDetailTabChange = (tab: AccountDetailTab) => {
    setSearchParams(
      (current) => {
        const next = new URLSearchParams(current);
        if (tab === "holdings") {
          next.delete("tab");
        } else {
          next.set("tab", tab);
        }
        if (tab !== "snapshots") {
          next.delete("snapshotDate");
          next.delete("snapshotId");
          next.delete("healthContext");
        }
        return next;
      },
      { replace: true },
    );
  };

  const isAccountActivitiesTabActive = activeAccountDetailTab === "activities";
  // An account in Spending lists its activities as Spending does. Until that is
  // known neither list shows, so one doesn't flash before the other.
  const canBeInSpending = isSpendingAccountType(account?.accountType);
  const spendingSettings = useSpendingSettings();
  const isInSpending =
    canBeInSpending && spendingSettings.isEnabled && spendingSettings.accountIds.includes(id);
  // Spending leaves out trades, dividends, conversions and the like, and no
  // other list shows them for this account, so one that has any keeps the table.
  const otherActivities = useQuery<number, Error>({
    queryKey: ["activities", "outsideSpending", id, account?.accountType],
    queryFn: async () => {
      const listed: string[] = getActivityTypesForAccount(account?.accountType);
      const activityTypes = ACTIVITY_TYPES.filter((type) => !listed.includes(type));
      const response = await searchActivities(0, 1, { accountIds: [id], activityTypes }, "");
      return response.meta.totalRowCount;
    },
    enabled: isInSpending,
  });
  const isActivityListPending =
    canBeInSpending && (spendingSettings.isLoading || (isInSpending && otherActivities.isLoading));
  const usesSpendingList = isInSpending && otherActivities.data === 0;
  const spendingListRef = useRef<SpendingTransactionsTabHandle>(null);
  const usesActivityTable = !usesSpendingList && !isActivityListPending;
  const accountActivityAccountIds = useMemo(
    () => (isAccountActivitiesTabActive && account && usesActivityTable ? [id] : EMPTY_ACCOUNT_IDS),
    [account, id, isAccountActivitiesTabActive, usesActivityTable],
  );
  const accountActivitiesSearch = useActivitySearch({
    mode: "infinite",
    filters: {
      accountIds: accountActivityAccountIds,
      activityTypes: EMPTY_ACTIVITY_TYPES,
    },
    searchQuery: "",
    sorting: accountActivitiesSorting,
    includeCashBalances: showsCashBalances,
  });

  const activityFormAccounts = useMemo<AccountSelectOption[]>(
    () =>
      accounts
        .filter((acc) => !acc.isArchived)
        .map((acc) => ({
          value: acc.id,
          label: acc.name,
          currency: acc.currency,
          accountType: acc.accountType,
          platformId: acc.platformId,
          restrictionLevel: getActivityRestrictionLevel(acc),
        })),
    [accounts],
  );

  // Format date range for snapshot query
  const snapshotDateFrom = dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const snapshotDateTo = dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;

  // Query snapshots for chart markers (only when toggle is on)
  // Filtered by the chart's visible date range
  const { data: snapshots } = useQuery<SnapshotInfo[], Error>({
    queryKey: [...QueryKeys.snapshots(id), snapshotDateFrom, snapshotDateTo],
    queryFn: () => getSnapshots(id, snapshotDateFrom, snapshotDateTo),
    enabled: showSnapshotMarkers && !!account,
  });

  // Extract snapshot dates for chart markers (used in HOLDINGS mode)
  const snapshotDates = useMemo(() => {
    if (!snapshots) return [];
    return snapshots.filter((snapshot) => snapshot.isDateValid).map((s) => s.snapshotDate);
  }, [snapshots]);

  // In TRANSACTIONS mode, fetch activity dates for markers (snapshot dates include
  // carry-forward days with no activities, so we need actual activity dates instead)
  const { data: activityMarkerTypes } = useQuery<Map<string, Set<ActivityType>>, Error>({
    queryKey: ["activities", "markerTypes", id, snapshotDateFrom, snapshotDateTo, appTimezone],
    queryFn: async () => {
      const response = await searchActivities(
        0,
        1000,
        { accountIds: [id], dateFrom: snapshotDateFrom, dateTo: snapshotDateTo },
        "",
        { id: "date", desc: true },
      );
      const types = new Map<string, Set<ActivityType>>();
      response.data.forEach((a) => {
        // The day the backend filtered by, in the configured time zone.
        const d = toDateKey(a.date, appTimezone);
        if (!d) return;
        if (!types.has(d)) types.set(d, new Set());
        types.get(d)!.add(a.activityType);
      });
      return types;
    },
    enabled: showSnapshotMarkers && !isHoldingsMode && !!account,
  });

  // Use activity dates for TRANSACTIONS mode, snapshot dates for HOLDINGS mode
  const markerDates = isHoldingsMode ? snapshotDates : [...(activityMarkerTypes?.keys() ?? [])];

  // Mixed-type days show how many types landed on them, since one letter can't describe them
  const markerLabels = useMemo(() => {
    if (isHoldingsMode || !activityMarkerTypes) return undefined;
    const labels = new Map<string, { label: string; tone: HistoryChartMarkerTone }>();
    activityMarkerTypes.forEach((types, date) => {
      const [type] = types;
      labels.set(
        date,
        types.size === 1
          ? {
              label: activityMarkerLabel(type),
              tone: activityMarkerTone(type),
            }
          : { label: String(types.size), tone: "default" },
      );
    });
    return labels;
  }, [isHoldingsMode, activityMarkerTypes]);

  // Query activities for selected date (Transactions mode marker click)
  const { data: dateActivities, isLoading: isDateActivitiesLoading } = useQuery<
    ActivityDetails[],
    Error
  >({
    queryKey: ["activities", "byDate", id, selectedActivityDate],
    queryFn: async () => {
      if (!selectedActivityDate) return [];
      const response = await searchActivities(
        0,
        100,
        { accountIds: [id], dateFrom: selectedActivityDate, dateTo: selectedActivityDate },
        "",
        { id: "date", desc: true },
      );
      return response.data;
    },
    enabled: isActivitySheetOpen && !!selectedActivityDate,
  });

  // Group accounts by type for the selector: visible accounts, plus this one if hidden
  const accountsByType = useMemo(() => {
    const grouped: Record<string, Account[]> = {};
    accounts
      .filter((acc) => acc.isActive || acc.id === id)
      .forEach((acc) => {
        if (!grouped[acc.accountType]) {
          grouped[acc.accountType] = [];
        }
        grouped[acc.accountType].push(acc);
      });
    return Object.entries(grouped);
  }, [accounts, id]);

  const accountTrackedItem: TrackedItem | undefined = useMemo(() => {
    if (account && supportsPerformance) {
      return { id: account.id, type: "account", name: account.name };
    }
    return undefined;
  }, [account, supportsPerformance]);

  const performanceDateRange = getPerformanceDateRangeForRequest(dateRange, selectedIntervalCode);

  // Pass tracking mode to the performance hook for SOTA calculations
  const {
    data: performanceResponse,
    isLoading: isPerformanceHistoryLoading,
    isRecalculating,
    hasErrors: hasPerformanceError,
    errorMessages: performanceErrorMessages,
  } = useCalculatePerformanceHistory({
    reportingCurrency: "account",
    selectedItems: accountTrackedItem ? [accountTrackedItem] : [],
    dateRange: performanceDateRange,
    trackingMode: isHoldingsMode ? "HOLDINGS" : "TRANSACTIONS",
  });

  const history = performanceResponse?.[0];
  const accountPerformance =
    history && history.scope.currency === account?.currency ? history : null;

  const { valuationHistory, isLoading: isValuationHistoryLoading } = useValuationHistory(
    dateRange,
    { type: "account", accountId: id },
  );
  const {
    currentValuation: liveCurrentValuation,
    isLoading: isCurrentValuationLoading,
    error: currentValuationError,
  } = useCurrentValuation(
    { type: "account", accountId: id },
    { includeAccounts: true, enabled: Boolean(id) },
  );

  const currentValuation = valuationHistory?.[valuationHistory.length - 1];
  const currentAccountValuation = liveCurrentValuation?.accounts[0];
  const metricsValuation = useMemo(() => {
    if (!currentValuation || !currentAccountValuation) return currentValuation;

    return {
      ...currentValuation,
      valueStatus: currentAccountValuation.accountValueStatus ?? currentValuation.valueStatus,
      accountCurrency: currentAccountValuation.accountCurrency,
      baseCurrency: currentAccountValuation.baseCurrency,
      cashBalance: currentAccountValuation.cashBalance,
      investmentMarketValue: currentAccountValuation.investmentMarketValue,
      totalValue: currentAccountValuation.totalValue,
      cashBalanceBase: currentAccountValuation.cashBalanceBase,
      investmentMarketValueBase: currentAccountValuation.investmentMarketValueBase,
      totalValueBase: currentAccountValuation.totalValueBase,
      calculatedAt: currentAccountValuation.calculatedAt,
    };
  }, [currentAccountValuation, currentValuation]);
  const currentCashBalanceIsNegative =
    currentValuation !== undefined &&
    isNegativeCashAmount(currentValuation.cashBalance, currentValuation.accountCurrency);
  const shouldLoadCashAuditValuationHistory =
    currentCashBalanceIsNegative && !isHoldingsMode && !isLiabilityAccount;

  const {
    valuationHistory: cashAuditValuationHistory,
    isLoading: isCashAuditValuationHistoryLoading,
  } = useValuationHistory(
    undefined,
    { type: "account", accountId: id },
    {
      enabled: shouldLoadCashAuditValuationHistory,
    },
  );

  const selectedActivityDateValuation = useMemo(() => {
    if (!selectedActivityDate) return null;
    const selectedDateKey = toDateKey(selectedActivityDate, appTimezone);
    const histories = [valuationHistory, cashAuditValuationHistory];
    for (const history of histories) {
      const valuation = history?.find(
        (item) => toDateKey(item.valuationDate, appTimezone) === selectedDateKey,
      );
      if (valuation) return valuation;
    }
    return null;
  }, [appTimezone, cashAuditValuationHistory, selectedActivityDate, valuationHistory]);

  const currentNegativeCashRun = useMemo(() => {
    if (isHoldingsMode || isLiabilityAccount || !cashAuditValuationHistory) return null;
    return getCurrentNegativeCashRun(cashAuditValuationHistory, appTimezone);
  }, [appTimezone, cashAuditValuationHistory, isHoldingsMode, isLiabilityAccount]);

  const firstVisibleNegativeCashValuation = useMemo(() => {
    if (isHoldingsMode || isLiabilityAccount || !valuationHistory) return null;
    return (
      valuationHistory.find((valuation) =>
        isNegativeCashAmount(valuation.cashBalance, valuation.accountCurrency),
      ) ??
      currentNegativeCashRun?.firstNegativeValuation ??
      null
    );
  }, [currentNegativeCashRun, isHoldingsMode, isLiabilityAccount, valuationHistory]);

  const cashAuditRunStartDate = toDateKey(
    currentNegativeCashRun?.firstNegativeValuation.valuationDate,
    appTimezone,
  );
  const cashAuditPreviousDate = toDateKey(
    currentNegativeCashRun?.previousNonNegativeValuation?.valuationDate,
    appTimezone,
  );
  const cashAuditDateFrom = offsetDateKey(cashAuditPreviousDate, -1);
  const cashAuditDateTo = offsetDateKey(cashAuditRunStartDate, 1);

  const { data: cashAuditActivities = [], isLoading: isCashAuditActivitiesLoading } = useQuery<
    ActivityDetails[],
    Error
  >({
    queryKey: ["activities", "cashAudit", id, cashAuditDateFrom, cashAuditDateTo],
    queryFn: async () => {
      if (!cashAuditDateTo) return [];
      return getCashAuditActivities(id, cashAuditDateFrom, cashAuditDateTo);
    },
    enabled:
      !!account && currentCashBalanceIsNegative && !!currentNegativeCashRun && !!cashAuditDateTo,
  });

  const negativeCashAuditTarget = useMemo(
    () =>
      buildCashAuditReviewTarget(
        currentNegativeCashRun,
        cashAuditActivities,
        appTimezone,
        isLiabilityAccount,
      ),
    [appTimezone, cashAuditActivities, currentNegativeCashRun, isLiabilityAccount],
  );

  const selectedCashAuditTarget =
    toDateKey(selectedActivityDate, appTimezone) === negativeCashAuditTarget?.activityDate
      ? negativeCashAuditTarget
      : null;
  const selectedCashAuditActivities = useMemo(() => {
    if (!selectedCashAuditTarget) return undefined;
    return cashAuditActivities.filter(
      (activity) => toDateKey(activity.date, appTimezone) === selectedCashAuditTarget.activityDate,
    );
  }, [appTimezone, cashAuditActivities, selectedCashAuditTarget]);

  const isAllTime = performanceDateRange === undefined;
  // The side panel always covers inception. ALL already has the same result.
  const needsSummary = !isAllTime && !isHoldingsMode && supportsPerformance;
  const { data: lifetimeSummary, error: summaryError } = usePerformanceSummary({
    reportingCurrency: "account",
    itemId: account?.id ?? "",
    enabled: needsSummary,
  });
  const summaryPending = needsSummary && isAccountPerformancePending(summaryError);
  const validSummary =
    needsSummary &&
    (!summaryError || summaryPending) &&
    lifetimeSummary?.scope?.currency === account?.currency
      ? lifetimeSummary
      : null;
  const lifetime = isAllTime ? accountPerformance : validSummary;
  const allTimePerformance = supportsPerformance ? lifetime : undefined;
  const showAllTime = isAllTime && !isHoldingsMode;
  const gainLossAmountToDisplay = showAllTime
    ? accountAllTimeGain(metricsValuation, allTimePerformance)
    : performancePeriodPnl(accountPerformance);
  const accountReturnResult =
    showAllTime && metricsValuation && !isValuationComplete(metricsValuation.valueStatus)
      ? null
      : accountPerformance;
  const displayedValueCurrency =
    account?.currency ??
    currentAccountValuation?.accountCurrency ??
    currentValuation?.accountCurrency ??
    baseCurrency;
  const displayedTotalValue =
    currentAccountValuation?.totalValue ??
    (!isCurrentValuationLoading && !currentValuationError ? currentValuation?.totalValue : 0) ??
    0;
  const displayedSourceDataAsOf =
    currentAccountValuation?.sourceDataAsOf ??
    (!currentAccountValuation && !isCurrentValuationLoading && !currentValuationError
      ? currentValuation?.calculatedAt
      : undefined);
  const displayedValuationNotices =
    currentAccountValuation?.warnings ?? liveCurrentValuation?.summary.warnings;
  const isCurrentValuationUnavailable =
    !isCurrentValuationLoading &&
    (!isValuationComplete(currentAccountValuation?.accountValueStatus) ||
      (!currentAccountValuation && Boolean(currentValuationError)));
  const chartData: HistoryChartData[] = useMemo(() => {
    if (!valuationHistory) return [];
    // A day the engine could not fully convert carries a partial value; it
    // is not plotted rather than drawn as if it were complete.
    return valuationHistory.map((valuation: AccountValuation) => ({
      isUnavailable: !isValuationComplete(valuation.valueStatus),
      date: valuation.valuationDate,
      totalValue: valuation.totalValue,
      netContribution: valuation.netContribution,
      currency: valuation.accountCurrency,
    }));
  }, [valuationHistory]);

  const isLoading = isAccountsLoading || isValuationHistoryLoading;

  // Callback for IntervalSelector
  const handleIntervalSelect = (code: TimePeriod) => {
    setSelectedIntervalCode(code);
  };

  const handleAccountSwitch = (selectedAccount: Account) => {
    navigate(`/accounts/${selectedAccount.id}`);
    setDesktopSelectorOpen(false);
    setMobileSelectorOpen(false);
  };

  const exploreLink = (
    <Link
      to={`/activities?account=${id}`}
      className={cn(
        buttonVariants({ variant: "ghost", size: "sm" }),
        "inline-flex items-center gap-1.5",
        "shrink-0",
      )}
    >
      {t("account:explore")}
      <Icons.ArrowRight className="h-3.5 w-3.5 rtl:rotate-180" />
    </Link>
  );
  // One tab needs no row of its own: the Spending list shows the link with its
  // controls.
  const exploreInList = usesSpendingList && accountDetailTabs.length === 1;
  const accountActivitiesContent = isActivityListPending ? (
    <div className="space-y-2">
      <Skeleton className="h-12" />
      <Skeleton className="h-12" />
      <Skeleton className="h-12" />
    </div>
  ) : usesSpendingList ? (
    <SpendingTransactionsTab
      key={id}
      ref={spendingListRef}
      accountId={id}
      action={exploreInList ? exploreLink : undefined}
    />
  ) : isMobile ? (
    // Activities load when their section opens. Until then the section keeps a
    // screen's height: a shorter page would pull the scroll position up.
    <div className={cn("space-y-4", accountActivitiesSearch.isLoading && "min-h-dvh")}>
      <ActivityTableMobile
        activities={accountActivitiesSearch.data}
        isLoading={accountActivitiesSearch.isLoading}
        isCompactView={true}
        display={activityListDisplay}
        accountTypeById={accountTypeById}
        groupByDay={isActivitiesDateOrder}
        handleEdit={handleActivityEdit}
        handleDelete={handleActivityDelete}
        onDuplicate={handleActivityDuplicate}
        onAdd={() => navigate(`/activities/manage?account=${id}`)}
        onImport={() => navigate(`/import?account=${id}`)}
        onLoadMore={accountActivitiesSearch.fetchNextPage}
        hasNextPage={accountActivitiesSearch.hasNextPage}
        isFetching={accountActivitiesSearch.isFetching}
        isFetchingNextPage={accountActivitiesSearch.isFetchingNextPage}
        hasLoadMoreError={accountActivitiesSearch.isFetchNextPageError}
      />
      <ActivityPagination
        isFetching={accountActivitiesSearch.isFetchingNextPage}
        totalFetched={accountActivitiesSearch.data.length}
        totalCount={accountActivitiesSearch.totalRowCount}
      />
    </div>
  ) : (
    <>
      <ActivityTable
        activities={accountActivitiesSearch.data}
        isLoading={accountActivitiesSearch.isLoading}
        sorting={accountActivitiesSorting}
        onSortingChange={setAccountActivitiesSorting}
        accountTypeById={accountTypeById}
        groupByDay={isActivitiesDateOrder}
        handleEdit={handleActivityEdit}
        handleDelete={handleActivityDelete}
        onAdd={() => navigate(`/activities/manage?account=${id}`)}
        onImport={() => navigate(`/import?account=${id}`)}
        onLoadMore={accountActivitiesSearch.fetchNextPage}
        hasNextPage={accountActivitiesSearch.hasNextPage}
        isFetching={accountActivitiesSearch.isFetching}
        isFetchingNextPage={accountActivitiesSearch.isFetchingNextPage}
        hasLoadMoreError={accountActivitiesSearch.isFetchNextPageError}
      />
      <ActivityPagination
        isFetching={accountActivitiesSearch.isFetchingNextPage}
        totalFetched={accountActivitiesSearch.data.length}
        totalCount={accountActivitiesSearch.totalRowCount}
      />
    </>
  );

  const accountDetailsContent = (
    <div className="space-y-4">
      {(accountDetailTabs.length > 1 ||
        (activeAccountDetailTab === "activities" && !exploreInList)) && (
        <div className="flex items-center justify-between gap-2 sm:gap-3">
          {accountDetailTabs.length > 1 ? (
            <AnimatedToggleGroup<AccountDetailTab>
              items={accountDetailTabs}
              value={activeAccountDetailTab}
              onValueChange={handleAccountDetailTabChange}
              size={isMobile ? "compact" : "default"}
              className="min-w-0"
            />
          ) : (
            <div />
          )}

          {activeAccountDetailTab === "activities" && exploreLink}
        </div>
      )}

      {activeAccountDetailTab === "holdings" ? (
        <AccountHoldings
          accountId={id}
          showEmptyState={true}
          showTitle={false}
          onAddHoldings={() => setIsEditingHoldings(true)}
        />
      ) : activeAccountDetailTab === "activities" ? (
        accountActivitiesContent
      ) : account ? (
        <AccountSnapshotHistory
          account={account}
          canEditSnapshots={canEditHoldingsDirectly}
          highlightedSnapshotDate={invalidSnapshotDate}
          highlightedSnapshotId={invalidSnapshotId}
          invalidSnapshotContext={isInvalidSnapshotContext}
          onInvalidSnapshotRemediated={clearInvalidSnapshotContext}
          onAddSnapshot={() => {
            setEditingSnapshotDate(null);
            setIsEditingHoldings(true);
          }}
        />
      ) : null}
    </div>
  );

  const manageActions: ActionPaletteGroup = {
    title: t("account:action_group_manage"),
    items: [
      ...(account
        ? [
            {
              icon: Icons.Pencil,
              label: t("account:edit_account"),
              onClick: () => setIsEditingAccount(true),
            },
            // Like Settings › Accounts, both leave out `meta` to keep the stored settings.
            {
              icon: account.isActive ? Icons.EyeOff : Icons.Eye,
              label: account.isActive
                ? t("settings:accounts.operations_hide")
                : t("settings:accounts.operations_show"),
              onClick: () =>
                updateAccountMutation.mutate({
                  ...account,
                  meta: undefined,
                  isActive: !account.isActive,
                }),
            },
            {
              icon: Icons.FileArchive,
              label: t("settings:accounts.operations_archive"),
              onClick: () => setIsArchivingAccount(true),
            },
          ]
        : []),
      {
        icon: Icons.Clock,
        label: t("account:action_recalculate_history"),
        onClick: () => recalculatePortfolioMutation.mutate(),
      },
    ],
  };

  return (
    <Page>
      <PageHeader
        onBack={goBack}
        actions={
          <ActionPalette
            open={actionPaletteOpen}
            onOpenChange={setActionPaletteOpen}
            groups={
              canEditHoldingsDirectly
                ? ([
                    {
                      title: t("account:action_group_holdings"),
                      items: [
                        {
                          icon: Icons.Pencil,
                          label: t("account:update_holdings_title"),
                          onClick: () => {
                            setEditingSnapshotDate(null);
                            setIsEditingHoldings(true);
                          },
                        },
                        {
                          icon: Icons.Import,
                          label: t("account:action_import_csv"),
                          onClick: () => navigate(`/import?account=${id}`),
                        },
                      ],
                    },
                    manageActions,
                  ] satisfies ActionPaletteGroup[])
                : ([
                    {
                      title: isLiabilityAccount
                        ? t("account:action_group_activity")
                        : t("account:action_group_transactions"),
                      items: [
                        ...(usesSpendingList || !isLiabilityAccount
                          ? [
                              {
                                icon: Icons.Plus,
                                label: t("account:action_record_transaction"),
                                // The Spending list has its own form, set to this account.
                                // The list is not there while another tab is open.
                                onClick: () =>
                                  spendingListRef.current
                                    ? spendingListRef.current.openAddForm()
                                    : navigate(`/activities/manage?account=${id}`),
                              },
                            ]
                          : []),
                        ...(isHoldingsMode || isLiabilityAccount
                          ? []
                          : [
                              {
                                icon: Icons.Holdings,
                                label: t("account:action_transfer_holdings"),
                                onClick: () => setShowBulkHoldingsForm(true),
                              },
                            ]),
                        {
                          icon: Icons.Import,
                          label: t("account:action_import_csv"),
                          onClick: () => navigate(`/import?account=${id}`),
                        },
                      ],
                    },
                    manageActions,
                  ] satisfies ActionPaletteGroup[])
            }
          />
        }
      >
        <div className="flex items-center gap-2" data-tauri-drag-region="true">
          {account && (
            <AccountTypeIconTile
              accountType={account.accountType}
              accountId={account.id}
              platformId={account.platformId}
              brokerLogo={brokerLogos.get(account.platformId ?? "")}
              className="size-9 rounded-lg [&_svg]:size-5"
            />
          )}
          <div className="flex min-w-0 flex-col justify-center">
            <div className="flex min-w-0 items-center">
              {/* Desktop account selector */}
              <div className="hidden min-w-0 sm:block">
                <Popover open={desktopSelectorOpen} onOpenChange={setDesktopSelectorOpen}>
                  <PopoverTrigger
                    render={
                      <Button
                        variant="ghost"
                        className="-ms-2 h-auto min-w-0 justify-start rounded-md px-2 py-1 text-start"
                        aria-label={t("account:switch_account")}
                      />
                    }
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      {account?.group ? (
                        <>
                          <span className="text-muted-foreground truncate text-base leading-tight font-semibold md:text-lg">
                            {account.group}
                          </span>
                          <span className="text-muted-foreground text-sm" aria-hidden="true">
                            &gt;
                          </span>
                        </>
                      ) : null}
                      <span className="truncate text-base leading-tight font-semibold md:text-lg">
                        {account?.name ?? t("account:account")}
                      </span>
                      <Icons.ChevronDown className="text-muted-foreground size-5 shrink-0" />
                    </span>
                  </PopoverTrigger>
                  <PopoverContent className="w-60 p-0" align="start">
                    <Command>
                      <CommandInput placeholder={t("account:search_accounts")} />
                      <CommandList>
                        <CommandEmpty>{t("account:no_accounts_found")}</CommandEmpty>
                        {accountsByType.map(([type, typeAccounts]) => (
                          <CommandGroup key={type} heading={type}>
                            {typeAccounts.map((acc) => {
                              const IconComponent = getAccountTypeIcon(acc.accountType);
                              return (
                                <CommandItem
                                  key={acc.id}
                                  value={`${acc.name} ${acc.currency}`}
                                  onSelect={() => handleAccountSwitch(acc)}
                                  className="flex items-center py-1.5"
                                >
                                  <IconComponent className="me-2 h-4 w-4" />
                                  <span>
                                    {acc.name} ({acc.currency})
                                  </span>
                                  <Icons.Check
                                    className={cn(
                                      "ms-auto h-4 w-4",
                                      account?.id === acc.id ? "opacity-100" : "opacity-0",
                                    )}
                                  />
                                </CommandItem>
                              );
                            })}
                          </CommandGroup>
                        ))}
                      </CommandList>
                    </Command>
                  </PopoverContent>
                </Popover>
              </div>

              {/* Mobile account selector */}
              <div className="block min-w-0 sm:hidden">
                <Sheet open={mobileSelectorOpen} onOpenChange={setMobileSelectorOpen}>
                  <SheetTrigger
                    render={
                      <Button
                        variant="ghost"
                        className="-ms-2 h-auto min-w-0 justify-start rounded-md px-2 py-1 text-start"
                        aria-label={t("account:switch_account")}
                      />
                    }
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      <span className="truncate text-base leading-tight font-semibold">
                        {account?.name ?? t("account:account")}
                      </span>
                      <Icons.ChevronDown className="text-muted-foreground h-5 w-5 shrink-0" />
                    </span>
                  </SheetTrigger>
                  <SheetContent side="bottom" className="mx-1 h-[80vh] rounded-t-4xl p-0">
                    <SheetHeader className="border-border border-b px-6 py-4">
                      <SheetTitle>{t("account:switch_account_title")}</SheetTitle>
                      <SheetDescription>{t("account:choose_account_to_view")}</SheetDescription>
                    </SheetHeader>
                    <ScrollArea className="h-[calc(80vh-5rem)] px-6 py-4">
                      <div className="space-y-6">
                        {accountsByType.map(([type, typeAccounts]) => (
                          <div key={type}>
                            <h3 className="text-muted-foreground mb-3 text-sm font-medium">
                              {type}
                            </h3>
                            <div className="space-y-2">
                              {typeAccounts.map((acc) => {
                                const IconComponent = getAccountTypeIcon(acc.accountType);
                                return (
                                  <button
                                    key={acc.id}
                                    onClick={() => handleAccountSwitch(acc)}
                                    className={cn(
                                      "hover:bg-accent active:bg-accent/80 flex w-full items-center gap-3 rounded-lg border p-3 text-start transition-colors focus:outline-none",
                                      account?.id === acc.id
                                        ? "border-primary bg-accent"
                                        : "border-transparent",
                                    )}
                                  >
                                    <div className="bg-primary/10 flex h-10 w-10 shrink-0 items-center justify-center rounded-full">
                                      <IconComponent className="text-primary h-5 w-5" />
                                    </div>
                                    <div className="min-w-0 flex-1">
                                      <div className="text-foreground truncate font-medium">
                                        {acc.name}
                                      </div>
                                      <div className="text-muted-foreground text-sm">
                                        {acc.currency}
                                      </div>
                                    </div>
                                    {account?.id === acc.id && (
                                      <Icons.Check className="text-primary h-5 w-5 shrink-0" />
                                    )}
                                  </button>
                                );
                              })}
                            </div>
                          </div>
                        ))}
                      </div>
                    </ScrollArea>
                  </SheetContent>
                </Sheet>
              </div>
            </div>
            <AccountHeaderDetails account={account} />
          </div>
        </div>
      </PageHeader>
      <PageContent>
        {hasHoldings && !isHoldingsLoading ? (
          <>
            <div className="grid grid-cols-1 gap-4 pt-0 lg:grid-cols-3">
              <Card className="col-span-1 overflow-hidden lg:col-span-2">
                <CardHeader className="flex flex-row items-center justify-between space-y-0">
                  <CardTitle className="text-md">
                    <div className="flex items-start gap-2">
                      <div>
                        {/* Only the value opens the update card on hover: the
                            return below opens its own popover, as on the Dashboard. */}
                        <PortfolioUpdateTrigger
                          lastCalculatedAt={displayedSourceDataAsOf}
                          notices={displayedValuationNotices}
                        >
                          <p className="pt-3 text-xl font-bold">
                            {isCurrentValuationLoading ? (
                              <Skeleton className="h-8 w-36" />
                            ) : isCurrentValuationUnavailable ? (
                              <span className="text-muted-foreground">
                                {t("account:not_available")}
                              </span>
                            ) : (
                              <PrivacyAmount
                                value={displayedTotalValue}
                                currency={displayedValueCurrency}
                              />
                            )}
                          </p>
                        </PortfolioUpdateTrigger>
                        {!hasPerformanceError && (
                          // One line tall in every state: the animated gain is taller than
                          // a line of text, so loading it in place of N/A, or hiding
                          // balances, would move the page below.
                          <div
                            data-testid="account-gain-row"
                            className="flex h-5 items-center gap-2 text-sm"
                          >
                            {gainLossAmountToDisplay == null ? (
                              <span className="text-muted-foreground text-sm font-light">
                                {t("account:not_available")}
                              </span>
                            ) : (
                              <GainAmount
                                className="text-sm font-light"
                                value={gainLossAmountToDisplay}
                                currency={displayedValueCurrency}
                                displayCurrency={false}
                              />
                            )}
                            <ReturnPercent
                              result={accountReturnResult}
                              variant="badge"
                              className="text-xs"
                              unavailableClassName="bg-foreground/10 rounded-md px-2 py-px text-xs font-light"
                            />
                          </div>
                        )}
                      </div>
                    </div>
                  </CardTitle>
                  <div className="-mt-3 flex items-center gap-1 self-start">
                    <PrivacyToggle />
                    <TooltipProvider>
                      <Tooltip>
                        <TooltipTrigger
                          render={
                            <Button
                              variant={showSnapshotMarkers ? "default" : "secondary"}
                              size="icon-xs"
                              className={cn(
                                "rounded-full",
                                !showSnapshotMarkers && "bg-secondary/50",
                              )}
                              onClick={() => setShowSnapshotMarkers(!showSnapshotMarkers)}
                              aria-label={
                                showSnapshotMarkers
                                  ? t("account:hide_snapshot_markers")
                                  : t("account:show_snapshot_markers")
                              }
                            />
                          }
                        >
                          <Icons.History className="size-5" />
                        </TooltipTrigger>
                        <TooltipContent>
                          <p>
                            {showSnapshotMarkers
                              ? t("account:hide_snapshot_markers")
                              : t("account:show_snapshot_markers")}
                          </p>
                        </TooltipContent>
                      </Tooltip>
                    </TooltipProvider>
                  </div>
                </CardHeader>
                <CardContent className="p-0">
                  <div className="w-full p-0">
                    <div className="flex w-full flex-col">
                      <div className="h-120 w-full">
                        <HistoryChart
                          data={chartData}
                          isLoading={false}
                          color="var(--investments)"
                          showMarkers={showSnapshotMarkers}
                          snapshotDates={markerDates}
                          markerLabels={markerLabels}
                          onMarkerClick={(date) => {
                            if (isHoldingsMode) {
                              // Holdings mode: open edit holdings sheet
                              setEditingSnapshotDate(date);
                              setIsEditingHoldings(true);
                            } else {
                              // Transactions mode: open activities sheet for this date
                              setSelectedActivityDate(date);
                              setIsActivitySheetOpen(true);
                            }
                          }}
                        />
                        <IntervalSelector
                          className="relative start-0 end-0 bottom-10 z-10"
                          onIntervalSelect={handleIntervalSelect}
                          isLoading={isValuationHistoryLoading}
                          defaultValue={INITIAL_INTERVAL_CODE}
                        />
                      </div>
                    </div>
                  </div>
                </CardContent>
              </Card>

              <div className="flex min-h-0 flex-col gap-4">
                <AccountMetrics
                  valuation={metricsValuation}
                  performance={accountPerformance}
                  allTimePerformance={allTimePerformance}
                  cashCurrencySplit={liveCurrentValuation?.summary.cashCurrencySplit}
                  className="min-h-0 grow"
                  compact={showContributionLimitCard}
                  isLoading={isLoading}
                  isPerformanceLoading={isPerformanceHistoryLoading}
                  isRecalculating={isRecalculating || summaryPending}
                  performanceError={hasPerformanceError ? performanceErrorMessages[0] : undefined}
                  hideBalanceEdit={isHoldingsMode || isLiabilityAccount}
                  balanceEditDisabled={isCurrentValuationLoading || Boolean(currentValuationError)}
                  isHoldingsMode={isHoldingsMode}
                  isAllTime={isAllTime}
                  accountName={account?.name}
                  balanceLabel={
                    isLiabilityAccount ? t("account:balance_label") : t("account:cash_balance")
                  }
                  balanceWarning={
                    firstVisibleNegativeCashValuation && currentCashBalanceIsNegative
                      ? {
                          label: t("account:review_cash_impact"),
                          disabled: !negativeCashAuditTarget,
                          isLoading:
                            isCashAuditValuationHistoryLoading || isCashAuditActivitiesLoading,
                          onClick: () => {
                            if (!negativeCashAuditTarget) return;
                            setSelectedActivityDate(negativeCashAuditTarget.activityDate);
                            setIsActivitySheetOpen(true);
                          },
                        }
                      : undefined
                  }
                />
                {showContributionLimitCard && <AccountContributionLimit accountId={id} />}
              </div>
            </div>

            {accountDetailTabs.length > 0 ? (
              accountDetailsContent
            ) : (
              <AccountHoldings accountId={id} onAddHoldings={() => setIsEditingHoldings(true)} />
            )}
          </>
        ) : accountDetailTabs.length > 0 ? (
          <>
            {account && isLiabilityAccount && (
              <CreditCardOverview
                key={id}
                account={account}
                dateRange={dateRange}
                interval={selectedIntervalCode}
                onIntervalSelect={handleIntervalSelect}
              />
            )}
            {accountDetailsContent}
          </>
        ) : (
          <AccountHoldings
            accountId={id}
            showEmptyState={true}
            onAddHoldings={() => setIsEditingHoldings(true)}
          />
        )}
      </PageContent>

      {/* Holdings Edit Mode Sheet for manual HOLDINGS-mode accounts */}
      {account && canEditHoldingsDirectly && (
        <Sheet open={isEditingHoldings} onOpenChange={setIsEditingHoldings}>
          <SheetContent
            side={isMobile ? "bottom" : "inline-end"}
            className={cn(
              "flex h-full flex-col p-0",
              isMobile ? "mx-1 rounded-t-4xl [--overlay-max-height:90dvh]" : "w-full sm:max-w-2xl",
            )}
          >
            <SheetHeader className="border-b px-6 py-4">
              <SheetTitle>{t("account:update_holdings_title")}</SheetTitle>
              <SheetDescription>
                {t("account:update_holdings_desc", { name: account.name })}
              </SheetDescription>
            </SheetHeader>
            <div className="flex-1 overflow-hidden px-6">
              <HoldingsEditMode
                holdings={holdings}
                account={account}
                isLoading={isHoldingsLoading}
                onClose={() => {
                  setIsEditingHoldings(false);
                  setEditingSnapshotDate(null);
                }}
                existingSnapshotDate={editingSnapshotDate}
              />
            </div>
          </SheetContent>
        </Sheet>
      )}

      {isMobile ? (
        <MobileActivityForm
          key={selectedActivity?.id ?? "new"}
          accounts={activityFormAccounts}
          transferAccounts={activityFormAccounts}
          activity={selectedActivity}
          open={activityFormOpen}
          onClose={handleActivityFormClose}
        />
      ) : (
        <ActivityForm
          accounts={activityFormAccounts}
          transferAccounts={activityFormAccounts}
          activity={selectedActivity}
          open={activityFormOpen}
          onClose={handleActivityFormClose}
        />
      )}
      <ActivityDeleteModal
        isOpen={showActivityDeleteAlert}
        isDeleting={isActivityDeleting}
        linkedTransfer={!!selectedActivity?.sourceGroupId}
        conversion={isConversionActivity(selectedActivity)}
        onConfirm={handleActivityDeleteConfirm}
        onCancel={handleActivityDeleteCancel}
      />

      <ActivityDateSheet
        open={isActivitySheetOpen}
        onOpenChange={setIsActivitySheetOpen}
        date={selectedActivityDate}
        activities={selectedCashAuditActivities ?? dateActivities ?? []}
        isLoading={selectedCashAuditTarget ? isCashAuditActivitiesLoading : isDateActivitiesLoading}
        endingCashBalance={
          selectedCashAuditTarget?.endingCashBalance ?? selectedActivityDateValuation?.cashBalance
        }
        cashCurrency={
          selectedCashAuditTarget?.cashCurrency ??
          selectedActivityDateValuation?.accountCurrency ??
          account?.currency ??
          currentValuation?.accountCurrency
        }
        cashAuditTarget={selectedCashAuditTarget ?? undefined}
        isCreditCardAccount={isLiabilityAccount}
      />

      <AccountEditModal
        account={account}
        open={isEditingAccount}
        onClose={() => setIsEditingAccount(false)}
      />
      <ArchiveAccountDialog
        open={isArchivingAccount}
        onOpenChange={setIsArchivingAccount}
        onConfirm={() => {
          if (!account) return;
          updateAccountMutation.mutate(
            { ...account, meta: undefined, isArchived: true },
            // This page can't show an archived account.
            { onSuccess: goBack },
          );
        }}
      />

      {/* Bulk Holdings Modal for Transfer Holdings */}
      <BulkHoldingsModal
        open={showBulkHoldingsForm}
        onClose={() => setShowBulkHoldingsForm(false)}
        defaultAccount={account}
        onSuccess={() => {
          setShowBulkHoldingsForm(false);
        }}
      />
    </Page>
  );
};

export default AccountPage;
