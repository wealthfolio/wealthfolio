import { getCategoryLabel } from "@/lib/taxonomy-labels";
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { SortingState, VisibilityState } from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import { toast } from "sonner";
import { Link, useSearchParams } from "react-router-dom";
import { useTranslation } from "react-i18next";
import type { DateRange } from "react-day-picker";

import { deleteActivity, saveActivities, updateActivity } from "@/adapters";
import { chargeLinesForCopy } from "@/lib/activity-charges";
import { activityTexts, localizeActivityTypeName } from "@/lib/activity-utils";
import { generateId } from "@/lib/id";
import { useAccounts } from "@/hooks/use-accounts";
import { useIsCompactTableViewport, useIsMobileViewport } from "@/hooks/use-platform";
import { usePersistentState } from "@/hooks/use-persistent-state";
import {
  observeCurrentScrollOffset,
  useVirtualScrollContainer,
} from "@/hooks/use-virtual-scroll-container";
import { useHorizontalOverflow } from "@/hooks/use-horizontal-overflow";
import { useDebouncedValue } from "@/hooks/use-debounced-value";
import type { ListDisplayOption } from "@/components/view-menu";
import { InfiniteScrollTrigger } from "@/components/infinite-scroll-trigger";
import { useTaxonomy } from "@/hooks/use-taxonomies";
import { QueryKeys } from "@/lib/query-keys";
import { cn } from "@/lib/utils";
import type { Account, Activity, ActivityDetails, TaxonomyCategory } from "@/lib/types";
import { useSettingsContext } from "@/lib/settings-provider";

import {
  Button,
  buttonVariants,
  Checkbox,
  ColumnsPanel,
  Icons,
  Skeleton,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@wealthfolio/ui";

import { CashActivityForm } from "./cash-activity-form";
import { isActivityEditCancelled, useActivitySplitReview } from "./activity-split-review-provider";
import { ActivityForm } from "@/pages/activity/components/activity-form";
import { MobileActivityForm } from "@/pages/activity/components/mobile-forms/mobile-activity-form";
import { TransferMatchDialog } from "@/pages/activity/components/transfer-match-dialog";
import { hasFinalCashAmountForApproval } from "@/pages/activity/components/activity-data-grid/activity-utils";
import { nonCashTransferAssetKey } from "@/pages/activity/components/transfer-link-utils";
import {
  ActivityViewModeToggle,
  type ActivityViewMode,
} from "@/pages/activity/components/activity-view-controls";
import { attachTransferCounterpart } from "@/pages/activity/utils/transfer-counterpart";
import { useDuplicateActivity } from "@/pages/activity/hooks/use-duplicate-activity";
import {
  ACTIVITY_DATE_RANGE_KEY,
  fromDateRange,
  toDateRange,
  type ActivityDateRangeFilter,
} from "@/pages/activity/utils/date-range-filter";
import { clearActivityUrlDateFilters } from "@/pages/activity/utils/url-filters";
import { ActivityLoanPaymentSheet } from "@/pages/asset/alternative-assets/components/activity-loan-payment-sheet";
import { getActivityRestrictionLevel } from "@/lib/activity-restrictions";
import { ActivityStatus, ActivityType } from "@/lib/constants";
import type { AmountRange } from "./amount-range-filter";
import { DeleteTransactionsDialog, type DeletePreview } from "./delete-transactions-dialog";
import { TransactionCard } from "./transaction-card";
import { flattenDayGroups } from "@/lib/day-groups";
import { TransactionDayHeader, TransactionDayHeading } from "./transaction-day-header";
import { useTransactionFollowUps } from "./transaction-follow-ups";
import { TransactionRow } from "./transaction-row";
import { SpendingActivityDataGrid } from "./spending-activity-data-grid";
import { SplitTransactionSheet } from "./split-transaction-sheet";
import { TransactionsBulkBar, TransactionsPhoneBulkBar } from "./transactions-bulk-bar";
import { TransactionsFilterBar, type FilterOption } from "./transactions-filter-bar";
import type { QuickCategorizeScope } from "./quick-categorize-popover";
import {
  CASH_ACTIVITY_TYPES,
  getEffectiveCashActivityType,
  MANUAL_SAVING_KEY,
  isCreditCardAccountType,
  isSpendingAccountType,
} from "../lib/constants";
import { cashActivityFlowMetadata } from "../lib/cash-activity-form-utils";
import { PhoneListCards } from "@/components/phone-list";
import { Card } from "@wealthfolio/ui/components/ui/card";
import {
  getTransferLinkStatus,
  hasPayee,
  isTransferCashActivity,
  stableArr,
  cashFlowBuckets,
  toRowVM,
  groupRowsByDay,
  netSummary,
  type TransactionDayGroup,
  type TransactionRowVM,
} from "../lib/transactions-helpers";
import { payeeUndoToast } from "../lib/payee";
import { useCashActivityPage, useCashActivitySearch } from "../hooks/use-cash-activity-search";
import {
  useTransactionListColumns,
  type TransactionColumnId,
} from "../hooks/use-transaction-list-columns";
import { toActivityDetails } from "../lib/spending-grid";
import { localDateBoundaryToISOString } from "../lib/timezone";
import {
  useAssignActivityCategory,
  useBulkAssignCategories,
  useClearActivitySplits,
  useReplaceActivitySplits,
  useSetActivityEvent,
  useUnassignActivityCategory,
} from "../hooks/use-cash-activities";
import { assignActivityCategory } from "../adapters/cash-activities";
import { usePayeeFilterOptions } from "../hooks/use-payee-filter-options";
import {
  useRestoreClearedPayees,
  useResumeActivityPayees,
  useSetActivityPayees,
} from "../hooks/use-payees";
import { useEventTypes, useSpendingEvents } from "../hooks/use-spending-events";
import type { HandPayee, PayeeValue } from "../types/payee";
import { useSpendingSettings } from "../hooks/use-spending-settings";
import { invalidateSpendingCaches } from "../lib/invalidation";
import type {
  CashActivitySearchRequest,
  CashActivityStatusFilter,
  ActivitySplit,
  NewActivitySplit,
} from "../types/cash-activity";

/** What the transaction list shows besides the parts it always has. */
interface ListDisplay {
  bankDescription: boolean;
  account: boolean;
  balance: boolean;
}
/** The table saves its hidden columns with these; one not listed is shown. */
type TableDisplay = ListDisplay & VisibilityState;
const DEFAULT_LIST_DISPLAY: ListDisplay = { bankDescription: true, account: true, balance: true };
const DEFAULT_TABLE_DISPLAY: TableDisplay = { ...DEFAULT_LIST_DISPLAY };
/** A phone row keeps to two lines until the bank's text is asked for. */
const DEFAULT_PHONE_LIST_DISPLAY: ListDisplay = { ...DEFAULT_LIST_DISPLAY, bankDescription: false };

/** The heading cells of the transaction table's columns; the name takes what they leave. */
const COLUMN_HEAD_CLASS: Record<TransactionColumnId, string> = {
  time: "hidden w-20 px-3 md:table-cell",
  name: "px-3",
  category: "hidden w-44 px-3 sm:table-cell",
  amount: "w-28 px-3 text-end",
  balance: "hidden w-28 px-3 text-end sm:table-cell",
};

const SPENDING_TAXONOMY = "spending_categories";
const INCOME_TAXONOMY = "income_sources";
const SAVINGS_TAXONOMY = "savings_categories";

/**
 * Types a ledger row may be changed to from the transfer editor: the cash
 * types a Spending account holds. Trades and the like are not offered.
 */
const LEDGER_CHANGE_TYPES: readonly string[] = [
  ActivityType.DEPOSIT,
  ActivityType.WITHDRAWAL,
  ActivityType.FEE,
  ActivityType.INTEREST,
  ActivityType.TAX,
  ActivityType.CREDIT,
  "TRANSFER",
];

/**
 * Starting heights for virtualized rows, taken from the rendered layouts. They
 * only have to be close: every row reports its real height once measured, and
 * the estimate just keeps the scrollbar honest for rows still below the fold.
 */
const ROW_HEIGHT = 45;
const ROW_HEIGHT_HEADER = 34;
const MOBILE_ROW_HEIGHT = 58;
const MOBILE_HEADING_HEIGHT = 38;
/** Rows kept mounted past the viewport edge, so a fast flick stays painted. */
const OVERSCAN = 8;

/**
 * Parse a `YYYY-MM-DD` URL param as LOCAL midnight. `new Date("YYYY-MM-DD")`
 * interprets the string as UTC, which skews the day boundary in non-UTC
 * timezones and drops activities stored at local midnight. Mirrors how the
 * date picker (and `formatDateISO`) treat dates as local.
 */
function parseLocalDate(value: string): Date | undefined {
  const [y, m, d] = value.split("-").map(Number);
  if (!y || !m || !d) return undefined;
  return new Date(y, m - 1, d);
}

function parseSetParam(value: string | null): Set<string> {
  return new Set(value ? value.split(",").filter(Boolean) : []);
}

function setsEqual(a: Set<string>, b: Set<string>): boolean {
  if (a.size !== b.size) return false;
  for (const value of a) {
    if (!b.has(value)) return false;
  }
  return true;
}

function parseStatusParam(value: CashActivityStatusFilter | null): CashActivityStatusFilter {
  switch (value) {
    case "needs_review":
    case "uncategorized":
    case "categorized":
    case "no_payee":
    case "to_review":
      return value;
    default:
      return "all";
  }
}

function parseAmountRange(minParam: string | null, maxParam: string | null): AmountRange {
  const min = minParam != null ? Number(minParam) : null;
  const max = maxParam != null ? Number(maxParam) : null;
  return {
    min: min != null && Number.isFinite(min) ? min : null,
    max: max != null && Number.isFinite(max) ? max : null,
  };
}

function sameAmountRange(a: AmountRange, b: AmountRange): boolean {
  return a.min === b.min && a.max === b.max;
}

function parseDateRangeParams(start: string | null, end: string | null): DateRange | undefined {
  if (!start && !end) return undefined;
  return {
    from: start ? parseLocalDate(start) : undefined,
    to: end ? parseLocalDate(end) : undefined,
  };
}

const SEARCH_DEBOUNCE_MS = 300;

export interface SpendingTransactionsTabHandle {
  openAddForm: () => void;
}

interface SpendingTabProps {
  /**
   * Shows this account alone, on its own page: the list keeps its filters to
   * itself, apart from the URL and the date the Activities page stores, and
   * offers no grid. Give it the account as `key`, so another starts afresh.
   */
  accountId?: string;
  /** With `accountId`: shown beside the list's controls, such as a link. */
  action?: ReactNode;
}

/** Stands in for the page's URL when the list doesn't follow it. */
const NO_SEARCH_PARAMS = new URLSearchParams();

export const SpendingTransactionsTab = forwardRef<SpendingTransactionsTabHandle, SpendingTabProps>(
  function SpendingTransactionsTab({ accountId, action }, ref) {
    const { t } = useTranslation();
    const [pageSearchParams, setSearchParams] = useSearchParams();
    const searchParams = accountId ? NO_SEARCH_PARAMS : pageSearchParams;
    const urlCategoryId = searchParams.get("category");
    const urlSubcategoryId = searchParams.get("subcategory");
    const urlStartDate = searchParams.get("from");
    const urlEndDate = searchParams.get("to");
    const urlStatus = searchParams.get("status") as CashActivityStatusFilter | null;
    const urlTypes = searchParams.get("types");
    const urlAccount = searchParams.get("account");
    const urlAccounts = searchParams.get("accounts") ?? urlAccount;
    const urlEvents = searchParams.get("events");
    const urlPayees = searchParams.get("payees");
    const urlFlows = searchParams.get("flows");
    const urlSearchQuery = searchParams.get("q");
    const urlAmountMin = searchParams.get("amountMin");
    const urlAmountMax = searchParams.get("amountMax");

    const qc = useQueryClient();
    const reviewEdits = useActivitySplitReview();
    const { settings } = useSettingsContext();
    const appTimezone = settings?.timezone?.trim() || undefined;
    const applyingUrlParamsRef = useRef(false);

    const [editingActivity, setEditingActivity] = useState<TransactionRowVM | undefined>();
    const [splittingActivity, setSplittingActivity] = useState<TransactionRowVM | null>(null);
    const [showForm, setShowForm] = useState(false);
    const [showTransferForm, setShowTransferForm] = useState(false);
    const [transferFormActivity, setTransferFormActivity] = useState<
      Partial<ActivityDetails> | undefined
    >();
    const [transferMatchDialog, setTransferMatchDialog] = useState<{
      open: boolean;
      mode: "link" | "unlink";
      row: TransactionRowVM | null;
      /** Link mode: the suggested other side to select. */
      counterpartId?: string;
      /** The row as the edit form just saved it, when it saved first. */
      saved?: Activity;
    }>({ open: false, mode: "link", row: null });
    const [loanPaymentRow, setLoanPaymentRow] = useState<TransactionRowVM | null>(null);
    const [deletingIds, setDeletingIds] = useState<string[] | null>(null);
    const [deletePreview, setDeletePreview] = useState<DeletePreview | undefined>();

    const [searchInput, setSearchInput] = useState(urlSearchQuery ?? "");
    const searchInputRef = useRef(searchInput.trim());
    searchInputRef.current = searchInput.trim();
    const debouncedSearch = useDebouncedValue(searchInput.trim(), SEARCH_DEBOUNCE_MS);

    const [statusFilter, setStatusFilter] = useState<CashActivityStatusFilter>(
      parseStatusParam(urlStatus),
    );
    const [selectedTypes, setSelectedTypes] = useState<Set<string>>(() => parseSetParam(urlTypes));
    const [selectedAccounts, setSelectedAccounts] = useState<Set<string>>(() =>
      parseSetParam(urlAccounts),
    );
    const [selectedCategories, setSelectedCategories] = useState<Set<string>>(() =>
      parseSetParam(urlCategoryId),
    );
    const [selectedSubcategories, setSelectedSubcategories] = useState<Set<string>>(() =>
      parseSetParam(urlSubcategoryId),
    );
    const [selectedEvents, setSelectedEvents] = useState<Set<string>>(() =>
      parseSetParam(urlEvents),
    );
    const [selectedPayees, setSelectedPayees] = useState<Set<string>>(() =>
      parseSetParam(urlPayees),
    );
    const [selectedFlows, setSelectedFlows] = useState<Set<string>>(() => parseSetParam(urlFlows));
    const [amountRange, setAmountRange] = useState<AmountRange>(() =>
      parseAmountRange(urlAmountMin, urlAmountMax),
    );
    // Shared with the Investments tab and kept across visits. Dates in the URL
    // (links from the dashboard) win until the date is changed here.
    const [storedDateRange, setStoredDateRange] = usePersistentState<ActivityDateRangeFilter>(
      ACTIVITY_DATE_RANGE_KEY,
      {},
    );
    // An account's own list starts on all dates and keeps its date to itself:
    // a stored one would hide rows there without a word.
    const [accountDateRange, setAccountDateRange] = useState<DateRange | undefined>();
    const hasUrlDateRange = urlStartDate != null || urlEndDate != null;
    const pageDateRange = useMemo(
      () =>
        hasUrlDateRange
          ? parseDateRangeParams(urlStartDate, urlEndDate)
          : toDateRange({ from: storedDateRange.from, to: storedDateRange.to }),
      [hasUrlDateRange, urlStartDate, urlEndDate, storedDateRange.from, storedDateRange.to],
    );
    const dateRange = accountId ? accountDateRange : pageDateRange;
    const setDateRange = useCallback(
      (next: DateRange | undefined) => {
        if (accountId) {
          setAccountDateRange(next);
          return;
        }
        setStoredDateRange(fromDateRange(next));
        if (hasUrlDateRange) {
          setSearchParams((prev) => clearActivityUrlDateFilters(prev), { replace: true });
        }
      },
      [accountId, hasUrlDateRange, setSearchParams, setStoredDateRange],
    );

    useEffect(() => {
      applyingUrlParamsRef.current = true;
      setSearchInput((prev) => {
        const next = urlSearchQuery ?? "";
        return prev === next ? prev : next;
      });
      setStatusFilter((prev) => {
        const next = parseStatusParam(urlStatus);
        return prev === next ? prev : next;
      });
      setSelectedTypes((prev) => {
        const next = parseSetParam(urlTypes);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedAccounts((prev) => {
        const next = parseSetParam(urlAccounts);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedCategories((prev) => {
        const next = parseSetParam(urlCategoryId);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedSubcategories((prev) => {
        const next = parseSetParam(urlSubcategoryId);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedEvents((prev) => {
        const next = parseSetParam(urlEvents);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedPayees((prev) => {
        const next = parseSetParam(urlPayees);
        return setsEqual(prev, next) ? prev : next;
      });
      setSelectedFlows((prev) => {
        const next = parseSetParam(urlFlows);
        return setsEqual(prev, next) ? prev : next;
      });
      setAmountRange((prev) => {
        const next = parseAmountRange(urlAmountMin, urlAmountMax);
        return sameAmountRange(prev, next) ? prev : next;
      });
    }, [
      urlAccounts,
      urlAmountMax,
      urlAmountMin,
      urlCategoryId,
      urlEvents,
      urlFlows,
      urlPayees,
      urlSearchQuery,
      urlStatus,
      urlSubcategoryId,
      urlTypes,
    ]);

    // Sync filter state → URL params (debounced search included via
    // debouncedSearch). `replace: true` so each keystroke doesn't pollute
    // history. Empty/default values are removed from the URL so a "clean"
    // state reflects in the address bar.
    useEffect(() => {
      if (accountId) return;
      if (applyingUrlParamsRef.current) {
        applyingUrlParamsRef.current = false;
        return;
      }
      const next = new URLSearchParams(searchParams);
      const setOrDelete = (key: string, value: string | null | undefined) => {
        if (value && value.length > 0) next.set(key, value);
        else next.delete(key);
      };
      const setSet = (key: string, set: Set<string>) =>
        setOrDelete(key, set.size > 0 ? Array.from(set).join(",") : null);
      setOrDelete("status", statusFilter === "all" ? null : statusFilter);
      setSet("types", selectedTypes);
      setSet("accounts", selectedAccounts);
      if (searchParams.get("tab") === "spending") {
        next.delete("account");
      }
      setSet("category", selectedCategories);
      setSet("subcategory", selectedSubcategories);
      setSet("events", selectedEvents);
      setSet("payees", selectedPayees);
      setSet("flows", selectedFlows);
      setOrDelete("q", searchInputRef.current || null);
      setOrDelete("amountMin", amountRange.min != null ? String(amountRange.min) : null);
      setOrDelete("amountMax", amountRange.max != null ? String(amountRange.max) : null);
      // Only call setSearchParams when the serialized form actually changed,
      // otherwise React Router still bumps history.
      if (next.toString() !== searchParams.toString()) {
        setSearchParams(next, { replace: true });
      }
    }, [
      statusFilter,
      selectedTypes,
      selectedAccounts,
      selectedCategories,
      selectedSubcategories,
      selectedEvents,
      selectedPayees,
      selectedFlows,
      debouncedSearch,
      amountRange,
      accountId,
      searchParams,
      setSearchParams,
    ]);

    const [selectedRowIds, setSelectedRowIds] = useState<Set<string>>(new Set());
    /**
     * Mobile only. The card list hides its checkboxes until the user asks to
     * select, the way a phone list normally does — a checkbox on every row is a
     * permanent cost for an occasional task. The table has hover and keyboard
     * focus, so it reveals each row's checkbox on those instead.
     */
    const [selectionMode, setSelectionMode] = useState(false);

    const { accounts = [] } = useAccounts({ filterActive: false });
    const { accountIds: spendingAccountIds } = useSpendingSettings();
    const spendingAccounts = useMemo(() => {
      const includedIds = new Set(spendingAccountIds);
      return accounts.filter(
        (a: Account) => isSpendingAccountType(a.accountType) && includedIds.has(a.id),
      );
    }, [accounts, spendingAccountIds]);

    // All active accounts for the transfer form (same full list as the Investments tab uses)
    const transferFormAccounts = useMemo(
      () =>
        accounts
          .filter((a: Account) => !a.isArchived)
          .map((a: Account) => ({
            value: a.id,
            label: a.name,
            currency: a.currency,
            accountType: a.accountType,
            platformId: a.platformId,
            restrictionLevel: getActivityRestrictionLevel(a),
          })),
      [accounts],
    );

    const handleTransferClick = useCallback(
      (accountId: string) => {
        const account = accounts.find((a: Account) => a.id === accountId);
        setTransferFormActivity({
          activityType: isCreditCardAccountType(account?.accountType)
            ? ActivityType.TRANSFER_IN
            : ActivityType.TRANSFER_OUT,
          accountId,
        });
        setShowTransferForm(true);
      },
      [accounts],
    );

    const handleTransferFormClose = useCallback(() => {
      setShowTransferForm(false);
      setTransferFormActivity(undefined);
    }, []);
    const { data: events = [] } = useSpendingEvents();
    const { data: eventTypes = [] } = useEventTypes();
    const spending = useTaxonomy(SPENDING_TAXONOMY);
    const income = useTaxonomy(INCOME_TAXONOMY);
    const savings = useTaxonomy(SAVINGS_TAXONOMY);
    const assignMutation = useAssignActivityCategory();
    const bulkAssignMutation = useBulkAssignCategories();
    const unassignMutation = useUnassignActivityCategory();
    const replaceSplitsMutation = useReplaceActivitySplits();
    const clearSplitsMutation = useClearActivitySplits();
    const setEventMutation = useSetActivityEvent();
    const { offerCategory, offerPayee, dialogs: followUps } = useTransactionFollowUps();
    const { mutateAsync: setPayees } = useSetActivityPayees();
    const { mutate: restoreCleared } = useRestoreClearedPayees();
    const { mutateAsync: resumePayees } = useResumeActivityPayees();
    const payeeOptions = usePayeeFilterOptions();

    const allCategories = useMemo(() => {
      const map = new Map<string, TaxonomyCategory>();
      (spending.data?.categories ?? []).forEach((c) => map.set(c.id, c));
      (income.data?.categories ?? []).forEach((c) => map.set(c.id, c));
      (savings.data?.categories ?? []).forEach((c) => map.set(c.id, c));
      return map;
    }, [spending.data?.categories, income.data?.categories, savings.data?.categories]);

    const topLevelCategories = useMemo(
      () =>
        Array.from(allCategories.values())
          .filter((c) => !c.parentId)
          .sort((a, b) => a.sortOrder - b.sortOrder),
      [allCategories],
    );

    const subcategoriesForFilter = useMemo(() => {
      const all = Array.from(allCategories.values()).filter((c) => !!c.parentId);
      if (selectedCategories.size === 0) return all;
      return all.filter((c) => c.parentId && selectedCategories.has(c.parentId));
    }, [allCategories, selectedCategories]);

    const expandedCategoryIds = useMemo(() => {
      if (selectedCategories.size === 0) return undefined;
      const out = new Set<string>(selectedCategories);
      allCategories.forEach((c) => {
        if (c.parentId && selectedCategories.has(c.parentId)) out.add(c.id);
      });
      return [...out].sort();
    }, [selectedCategories, allCategories]);

    const searchRequest: Omit<CashActivitySearchRequest, "offset" | "limit"> = useMemo(() => {
      return {
        search: debouncedSearch || undefined,
        accountIds: accountId ? [accountId] : stableArr(selectedAccounts),
        activityTypes: stableArr(selectedTypes),
        categoryIds: expandedCategoryIds,
        subcategoryIds: stableArr(selectedSubcategories),
        eventIds: stableArr(selectedEvents),
        payeeIds: stableArr(selectedPayees),
        cashFlowBuckets: cashFlowBuckets(selectedFlows),
        status: statusFilter,
        startDate: dateRange?.from
          ? localDateBoundaryToISOString(dateRange.from, "start", appTimezone)
          : undefined,
        endDate: dateRange?.to
          ? localDateBoundaryToISOString(dateRange.to, "end", appTimezone)
          : undefined,
        minAmount: amountRange.min ?? undefined,
        maxAmount: amountRange.max ?? undefined,
        sortBy: "date",
        sortDir: "desc",
        // Filled only when the search covers exactly one account.
        includeCashBalances: true,
      };
    }, [
      debouncedSearch,
      accountId,
      selectedAccounts,
      selectedTypes,
      expandedCategoryIds,
      selectedSubcategories,
      selectedEvents,
      selectedPayees,
      selectedFlows,
      statusFilter,
      dateRange,
      appTimezone,
      amountRange,
    ]);

    const isMobile = useIsMobileViewport();
    const isCompactTableViewport = useIsCompactTableViewport();
    const [viewMode, setViewMode] = usePersistentState<ActivityViewMode>(
      "spending-activity-view-mode",
      "table",
    );
    // The grid needs the room of a desktop table; smaller screens keep the list.
    const showGrid = viewMode === "datagrid" && !isCompactTableViewport && !accountId;
    const [gridSorting, setGridSorting] = usePersistentState<SortingState>(
      "spending-datagrid-sorting",
      [{ id: "date", desc: true }],
    );
    const [gridPageSize, setGridPageSize] = usePersistentState("spending-datagrid-page-size", 50);
    const [gridPageIndex, setGridPageIndex] = useState(0);
    // The server sorts by date or amount; the list always runs newest first.
    const gridRequest = useMemo(() => {
      const sort = gridSorting[0];
      return {
        ...searchRequest,
        sortBy: sort?.id === "amount" ? ("amount" as const) : ("date" as const),
        sortDir: sort?.desc === false ? ("asc" as const) : ("desc" as const),
        includeCashBalances: false,
      };
    }, [gridSorting, searchRequest]);

    const listSearch = useCashActivitySearch(searchRequest, { enabled: !showGrid });
    const gridPage = useCashActivityPage(gridRequest, {
      pageIndex: gridPageIndex,
      pageSize: gridPageSize,
      enabled: showGrid,
    });
    const { items, isFetchingNextPage, isFetchNextPageError, hasNextPage, fetchNextPage } =
      listSearch;
    const { totalCount, net, baseCurrency, isLoading, isFetching, isError, error, refetch } =
      showGrid ? gridPage : listSearch;
    // Rows carry a balance only when the search covers one cash or
    // credit-card account, so their presence decides the column.
    const hasBalance = useMemo(() => items.some((item) => item.cashBalance != null), [items]);

    const accountById = useMemo(() => {
      const m = new Map<string, Account>();
      spendingAccounts.forEach((a) => m.set(a.id, a));
      return m;
    }, [spendingAccounts]);

    const eventsById = useMemo(() => new Map(events.map((e) => [e.id, e])), [events]);
    const eventTypeById = useMemo(() => new Map(eventTypes.map((t) => [t.id, t])), [eventTypes]);

    const rows: TransactionRowVM[] = useMemo(
      () => items.map((it) => toRowVM(it, allCategories)),
      [items, allCategories],
    );
    // The rows on screen now, in the list or the grid, for an undo that runs later.
    const shownRef = useRef(items);
    shownRef.current = showGrid ? gridPage.items : items;

    /** Account is only worth a slot in the row when the results span several. */
    const spansAccounts = useMemo(
      () => new Set(rows.map((r) => r.activity.accountId)).size > 1,
      [rows],
    );

    // Saved apart: the defaults differ, so a switch on one must not change the other.
    const phoneDisplay = usePersistentState(
      "spending-phone-list-display",
      DEFAULT_PHONE_LIST_DISPLAY,
    );
    const [tableDisplay, setTableDisplay] = usePersistentState<TableDisplay>(
      "spending-list-display",
      DEFAULT_TABLE_DISPLAY,
    );
    const [phoneListDisplay, setPhoneListDisplay] = phoneDisplay;
    const listDisplay: ListDisplay = isMobile ? phoneListDisplay : tableDisplay;
    const showAccount = spansAccounts && listDisplay.account;
    const showBalance = hasBalance && listDisplay.balance;
    const displayOption = (id: keyof ListDisplay, label: string): ListDisplayOption => ({
      id,
      label,
      checked: listDisplay[id],
      onChange: (checked) =>
        isMobile
          ? setPhoneListDisplay((prev) => ({ ...prev, [id]: checked }))
          : setTableDisplay((prev) => ({ ...prev, [id]: checked })),
    });
    // Account and Balance are offered only while the list has them to show.
    const nameOptions = [
      displayOption("bankDescription", t("spending:txTab.bankDescription")),
      ...(spansAccounts ? [displayOption("account", t("common:account"))] : []),
    ];
    const displayOptions = [
      ...nameOptions,
      ...(hasBalance ? [displayOption("balance", t("activity:table_balance"))] : []),
    ];

    const { table, columnIds, visibleColumns, hasCustomColumnOrder } = useTransactionListColumns({
      hasBalance,
      columnVisibility: tableDisplay,
      onColumnVisibilityChange: (updater) =>
        setTableDisplay((prev) => ({
          ...prev,
          ...(typeof updater === "function" ? updater(prev) : updater),
        })),
    });
    // The checkbox and row menu columns come on top of these.
    const columnCount = visibleColumns.length + 2;

    const dayGroups = useMemo(() => groupRowsByDay(rows, appTimezone), [rows, appTimezone]);

    /**
     * Selection only ever covers loaded rows, so summing them client-side is
     * exact — and it sums the same signed figure the server nets, so the two
     * readouts cannot disagree.
     */
    const selectedNet = useMemo(
      () =>
        netSummary(
          rows.filter((r) => selectedRowIds.has(r.activity.id)),
          baseCurrency,
        ),
      [rows, selectedRowIds, baseCurrency],
    );
    const bulkCategoryScope = useMemo<QuickCategorizeScope | null>(() => {
      if (selectedRowIds.size === 0) return null;
      const buckets = new Set(
        rows
          .filter((row) => selectedRowIds.has(row.activity.id))
          .map((row) => row.activity.cashFlowBucket),
      );
      if (buckets.size !== 1) return null;
      const [bucket] = [...buckets];
      if (bucket === "spending") return "expense";
      if (bucket === "income") return "income";
      if (bucket === "saving") return "saving";
      return null;
    }, [rows, selectedRowIds]);

    const filtersActive =
      !!debouncedSearch ||
      statusFilter !== "all" ||
      selectedTypes.size > 0 ||
      selectedAccounts.size > 0 ||
      selectedCategories.size > 0 ||
      selectedSubcategories.size > 0 ||
      selectedEvents.size > 0 ||
      selectedPayees.size > 0 ||
      selectedFlows.size > 0 ||
      amountRange.min != null ||
      amountRange.max != null ||
      !!dateRange?.from ||
      !!dateRange?.to;

    /**
     * Summed server-side over the whole filtered set before pagination, so it
     * describes the filter rather than the rows that happen to be loaded.
     */
    const filteredNet = filtersActive ? net : null;

    const clearAllFilters = useCallback(() => {
      setSearchInput("");
      setStatusFilter("all");
      setSelectedTypes(new Set());
      setSelectedAccounts(new Set());
      setSelectedCategories(new Set());
      setSelectedSubcategories(new Set());
      setSelectedEvents(new Set());
      setSelectedPayees(new Set());
      setSelectedFlows(new Set());
      setAmountRange({ min: null, max: null });
      setDateRange(undefined);
    }, [setDateRange]);

    const requestKey = useMemo(() => JSON.stringify(gridRequest), [gridRequest]);
    const [lastRequestKey, setLastRequestKey] = useState(requestKey);
    if (lastRequestKey !== requestKey) {
      setLastRequestKey(requestKey);
      setSelectedRowIds(new Set());
      setGridPageIndex(0);
    }
    // Deleting the last rows of the last page leaves fewer pages: step back to
    // the new last page instead of showing an empty one.
    const lastGridPage = Math.max(0, gridPage.pageCount - 1);
    if (showGrid && !gridPage.isFetching && gridPageIndex > lastGridPage) {
      setGridPageIndex(lastGridPage);
    }

    const { mutate: duplicateTransaction } = useDuplicateActivity({
      getActivityDetails: (row: TransactionRowVM) => toActivityDetails(row.activity),
      buildSingleCopy: ({ activity: a }) => {
        const activityType = getEffectiveCashActivityType(a);
        const supportsBoundary =
          activityType === ActivityType.CREDIT ||
          activityType === ActivityType.TRANSFER_IN ||
          activityType === ActivityType.TRANSFER_OUT;
        const flow = a.metadata?.flow as Record<string, unknown> | undefined;
        const boundaryMetadata =
          supportsBoundary && typeof flow?.is_external === "boolean"
            ? { flow: { is_external: flow.is_external } }
            : undefined;
        const flowMetadata =
          activityType === ActivityType.CREDIT
            ? cashActivityFlowMetadata(activityType, a.subtype, boundaryMetadata)
            : boundaryMetadata;
        const chargeLines = chargeLinesForCopy(a);
        return {
          idempotencyKey: generateId("manual-duplicate"),
          accountId: a.accountId,
          activityType,
          subtype: a.subtype,
          currency: a.currency,
          fxRate: a.fxRate ?? undefined,
          amount: a.amount,
          fee: a.fee,
          tax: a.tax,
          activityDate: new Date().toISOString(),
          comment: a.notes,
          description: a.description,
          metadata: flowMetadata || chargeLines ? { ...flowMetadata, ...chargeLines } : undefined,
        };
      },
      onSuccess: () => {
        invalidateSpendingCaches(qc);
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
        toast.success(t("spending:txTab.duplicated"));
      },
      onError: () => toast.error(t("spending:txTab.duplicateFailed")),
    });

    const handleDuplicate = useCallback(
      (row: TransactionRowVM) => duplicateTransaction(row),
      [duplicateTransaction],
    );

    const markReimbursementMutation = useMutation({
      mutationFn: async (row: TransactionRowVM) => {
        const a = row.activity;
        const [reviewed] = await reviewEdits([
          {
            id: a.id,
            accountId: a.accountId,
            activityType: "CREDIT",
            subtype: "REIMBURSEMENT",
            activityDate: a.activityDate,
            amount: Math.abs(Number.parseFloat(a.amount ?? "0")),
            currency: a.currency,
            comment: a.notes ?? null,
            metadata: cashActivityFlowMetadata("CREDIT", "REIMBURSEMENT", a.metadata),
          },
        ]);
        return updateActivity(reviewed);
      },
      onSuccess: (saved, row) => {
        invalidateSpendingCaches(qc);
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
        // The form opens on the row as saved. A synced row keeps its source
        // type and holds the reimbursement as an override, which replaces any
        // earlier one: built from the old row, the form showed that earlier
        // type, and saving it undid the reimbursement.
        const updatedRow: TransactionRowVM = {
          ...row,
          activity: {
            ...row.activity,
            ...saved,
            cashFlowBucket: "spending",
          },
          category: null,
          splitCount: 0,
        };
        setEditingActivity(updatedRow);
        setShowForm(true);
        toast.success(t("spending:txTab.markedReimbursement"));
      },
      onError: (error) => {
        if (!isActivityEditCancelled(error))
          toast.error(t("spending:txTab.markReimbursementFailed"));
      },
    });

    // Approving clears the review flag and posts a draft, through the same bulk
    // save as the grid's Approve: the server saves every row or none, and takes
    // both legs of a transfer in one request. Only the review fields are sent;
    // an update that leaves a field out keeps what is stored.
    const approveMutation = useMutation({
      mutationFn: async (approved: TransactionRowVM[]) => {
        const updates = await reviewEdits(
          approved.map(({ activity: a }) => ({
            id: a.id,
            accountId: a.accountId,
            // The type the row shows: a synced row keeps its source type and
            // holds the user's as an override, which the source type undoes.
            activityType: getEffectiveCashActivityType(a),
            activityDate: a.activityDate,
            currency: a.currency,
            needsReview: false,
            ...(a.status === ActivityStatus.DRAFT ? { status: ActivityStatus.POSTED } : {}),
          })),
        );
        const { errors } = await saveActivities({ updates });
        if (errors.length === 0) return;
        // One refused row stops them all, so say which: each reason once, with
        // the titles of the first rows it applies to.
        const titles = new Map<string, string[]>();
        for (const { id, message } of errors) {
          const refused = approved.find((row) => row.activity.id === id)?.activity;
          const texts = activityTexts(refused?.description, refused?.notes);
          const title = refused && (refused.payee?.name || texts.description || texts.note);
          titles.set(message, [...(titles.get(message) ?? []), ...(title ? [title] : [])]);
        }
        throw new Error(
          [...titles]
            .map(([message, names]) => {
              const shown = names.slice(0, 3).join(", ") + (names.length > 3 ? "…" : "");
              return shown ? `${shown}: ${message}` : message;
            })
            .join("; "),
        );
      },
      onError: (error: unknown, approved) => {
        if (!isActivityEditCancelled(error))
          toast.error(t("spending:txTab.approveFailedCount", { count: approved.length }), {
            description: error instanceof Error ? error.message : String(error),
          });
      },
      onSuccess: (_, approved) => {
        toast.success(t("spending:txTab.approvedCount", { count: approved.length }));
        // Only the approved rows leave the selection, so approving one row from
        // its menu leaves a selection alone.
        setSelectedRowIds((prev) => {
          const next = new Set(prev);
          approved.forEach((row) => next.delete(row.activity.id));
          return next;
        });
      },
      // Also after a failure, which usually means the list was out of date.
      onSettled: () => {
        invalidateSpendingCaches(qc);
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      },
    });
    // A row without its amount cannot be posted, so it is left out with a
    // message, as in the grid, rather than failing the rows approved with it.
    const approveRows = (reviewRows: TransactionRowVM[]) => {
      const approvable = reviewRows.filter(({ activity: a }) =>
        hasFinalCashAmountForApproval({
          ...a,
          activityType: getEffectiveCashActivityType(a) as ActivityType,
        }),
      );
      const incomplete = reviewRows.length - approvable.length;
      if (incomplete > 0)
        toast.error(t("activity:datagrid.approve_missing_amount", { count: incomplete }), {
          description: t("activity:datagrid.approve_missing_amount_description"),
        });
      if (approvable.length > 0) approveMutation.mutate(approvable);
    };
    const selectedReviewRows = rows.filter(
      (row) => row.needsReview && selectedRowIds.has(row.activity.id),
    );

    const deleteMutation = useMutation({
      mutationFn: async (ids: string[]) => {
        const results = await Promise.allSettled(ids.map((id) => deleteActivity(id)));
        return results;
      },
      onSuccess: (results) => {
        invalidateSpendingCaches(qc);
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
        const ok = results.filter((r) => r.status === "fulfilled").length;
        const failed = results.length - ok;
        if (ok > 0) toast.success(t("spending:txTab.deletedCount", { count: ok }));
        if (failed > 0) toast.error(t("spending:txTab.deleteFailedCount", { count: failed }));
        setDeletingIds(null);
        setDeletePreview(undefined);
        setSelectedRowIds(new Set());
      },
      onError: () => toast.error(t("spending:txTab.deleteFailed")),
    });

    const handleBulkCategorize = useCallback(
      async (taxonomyId: string, categoryId: string) => {
        const ids = Array.from(selectedRowIds);
        if (ids.length === 0) return;
        if (rows.some((row) => selectedRowIds.has(row.activity.id) && row.splitCount > 0)) {
          toast.error(t("spending:split.categoryProtected"));
          return;
        }
        try {
          const result = await bulkAssignMutation.mutateAsync(
            ids.map((activityId) => ({ activityId, taxonomyId, categoryId })),
          );
          toast.success(t("spending:txTab.categorizedCount", { count: result.length }));
          setSelectedRowIds(new Set());
        } catch {
          // Hook already toasts on error.
        }
        // Keep the selection on conflict so the user can review a corrected batch.
      },
      [selectedRowIds, rows, bulkAssignMutation, t],
    );

    const handleBulkSetEvent = useCallback(
      async (eventId: string | null) => {
        const ids = Array.from(selectedRowIds);
        const results = await Promise.allSettled(
          ids.map((activityId) => setEventMutation.mutateAsync({ activityId, eventId })),
        );
        const ok = results.filter((r) => r.status === "fulfilled").length;
        const failed = results.length - ok;
        if (ok > 0) {
          toast.success(
            eventId
              ? t("spending:txTab.taggedCount", { count: ok })
              : t("spending:txTab.clearedEventCount", { count: ok }),
          );
        }
        if (failed > 0) toast.error(t("spending:txTab.failedOnCount", { count: failed }));
        setSelectedRowIds(new Set());
      },
      [selectedRowIds, setEventMutation, t],
    );

    const handleSetPayee = useCallback(
      (activityIds: string[], payee: PayeeValue | null) =>
        // The hook reports a failure.
        setPayees({ activityIds, payee }).then(
          () => {
            if (payee && activityIds.length === 1) void offerPayee(activityIds[0]);
            return true;
          },
          () => false,
        ),
      [setPayees, offerPayee],
    );
    const handleResumePayee = useCallback(
      (activityIds: string[]) =>
        resumePayees(activityIds).then(
          () => true,
          () => false,
        ),
      [resumePayees],
    );
    /**
     * Sets payees by hand again, as they were before they were reset. The
     * reset left categories alone, so this does too. A row whose payee was
     * chosen by hand again since keeps that newer choice.
     */
    const handleRestorePayees = useCallback(
      async (links: HandPayee[]) => {
        const current = new Map(shownRef.current.map((item) => [item.id, item]));
        const byPayee = new Map<string | null, string[]>();
        for (const { activityId, payeeId } of links) {
          const now = current.get(activityId);
          if (now?.payeeByHand && (now.payee?.id ?? null) !== payeeId) continue;
          byPayee.set(payeeId, [...(byPayee.get(payeeId) ?? []), activityId]);
        }
        let restored = 0;
        for (const [payeeId, activityIds] of byPayee) {
          try {
            await setPayees({
              activityIds,
              payee: payeeId ? { id: payeeId } : null,
              categorize: false,
            });
            restored += activityIds.length;
          } catch {
            // The hook reports a failure; the other payees are still put back.
          }
        }
        if (restored > 0) toast.success(t("spending:payees.setCount", { count: restored }));
      },
      [setPayees, t],
    );
    const bulkPayeeIds = () =>
      rows
        .filter((row) => selectedRowIds.has(row.activity.id) && hasPayee(row.activity))
        .map((row) => row.activity.id);
    const clearedPayees = (ids: string[]) => {
      const links = new Map(rows.map((row) => [row.activity.id, row.activity.payeeLink]));
      return ids.map((activityId) => ({ activityId, link: links.get(activityId) ?? null }));
    };
    /** Only a payee the user set or cleared by hand can be reset. */
    const handPayees: HandPayee[] = rows
      .filter(
        (row) =>
          selectedRowIds.has(row.activity.id) && hasPayee(row.activity) && row.activity.payeeByHand,
      )
      .map((row) => ({ activityId: row.activity.id, payeeId: row.activity.payee?.id ?? null }));
    /** Transfers between the user's accounts have no payee and are left out. */
    const handleBulkPayee = async (
      change: (ids: string[]) => Promise<boolean>,
      ids = bulkPayeeIds(),
      /** Puts back what the change replaced, when it can be. */
      undo?: () => void,
    ) => {
      // Kept on a failure, so the selection can be tried again.
      if (ids.length > 0 && !(await change(ids))) return;
      if (ids.length > 0) {
        toast.success(
          t("spending:payees.setCount", { count: ids.length }),
          undo && payeeUndoToast(t, undo),
        );
      }
      setSelectedRowIds(new Set());
    };

    const clearSelection = useCallback(() => setSelectedRowIds(new Set()), []);

    const exitSelectionMode = useCallback(() => {
      setSelectionMode(false);
      setSelectedRowIds(new Set());
    }, []);

    const startSelecting = useCallback((id: string) => {
      setSelectionMode(true);
      setSelectedRowIds(new Set([id]));
    }, []);

    const savingMutation = useMutation({
      mutationFn: async ({
        row,
        categoryId,
      }: {
        row: TransactionRowVM;
        categoryId: string | null;
      }) => {
        const a = row.activity;
        // A reporting choice only. Omit financial fields and leave transfer flags alone.
        const [reviewed] = await reviewEdits([
          {
            id: a.id,
            accountId: a.accountId,
            activityType: getEffectiveCashActivityType(a),
            activityDate: a.activityDate,
            currency: a.currency,
            metadata: { [MANUAL_SAVING_KEY]: categoryId !== null },
          },
        ]);
        await updateActivity(reviewed);
        if (categoryId) {
          try {
            await assignActivityCategory(a.id, SAVINGS_TAXONOMY, categoryId);
          } catch {
            toast.error(t("spending:cashForm.categoryNotSaved"));
          }
        }
      },
      onSuccess: () => {
        invalidateSpendingCaches(qc);
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
        qc.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      },
      onError: (error) => {
        if (!isActivityEditCancelled(error))
          toast.error(t("common:notifications.failed_to_set_category"));
      },
    });

    const handleAssignCategory = useCallback(
      (activityId: string, taxonomyId: string, categoryId: string) => {
        assignMutation.mutate(
          { activityId, taxonomyId, categoryId },
          { onSuccess: () => void offerCategory(activityId, { taxonomyId, categoryId }) },
        );
      },
      [assignMutation, offerCategory],
    );
    const handleClearCategory = useCallback(
      (activityId: string, taxonomyId: string) => {
        unassignMutation.mutate({ activityId, taxonomyId });
      },
      [unassignMutation],
    );
    const handleSetEvent = useCallback(
      (activityId: string, eventId: string | null) => {
        setEventMutation.mutate({ activityId, eventId });
      },
      [setEventMutation],
    );
    const handleSaveSplits = useCallback(
      async (activityId: string, splits: NewActivitySplit[]) => {
        await replaceSplitsMutation.mutateAsync({ activityId, splits });
        toast.success(t("spending:txTab.splitSaved"));
      },
      [replaceSplitsMutation, t],
    );
    const handleReplaceSplitsWithCategory = useCallback(
      async (
        activityId: string,
        taxonomyId: string,
        categoryId: string,
        expectedSplits: ActivitySplit[],
      ) => {
        await bulkAssignMutation.mutateAsync([
          { activityId, taxonomyId, categoryId, expectedSplits },
        ]);
        toast.success(t("spending:txTab.categorizedCount", { count: 1 }));
      },
      [bulkAssignMutation, t],
    );
    const handleClearSplits = useCallback(
      async (activityId: string) => {
        await clearSplitsMutation.mutateAsync({ activityId });
        toast.success(t("spending:txTab.splitCleared"));
      },
      [clearSplitsMutation, t],
    );

    const handleEditRow = useCallback(
      async (row: TransactionRowVM) => {
        // A linked pair edits both legs together, and a conversion or a
        // security move needs the transfer editor's fields. A one-sided cash
        // transfer in the account's own currency is a plain cash row whose type
        // can change, so it opens the Spending form.
        const isPlainOneSided =
          getTransferLinkStatus(row.activity) === "unlinked" &&
          !nonCashTransferAssetKey(row.activity) &&
          row.activity.currency === accountById.get(row.activity.accountId)?.currency;
        if (isTransferCashActivity(row.activity) && !isPlainOneSided) {
          setEditingActivity(undefined);
          setShowForm(false);
          // Load the paired leg so the form pre-fills "To Account" (#1563).
          setTransferFormActivity(
            await attachTransferCounterpart(
              toActivityDetails(row.activity, accountById.get(row.activity.accountId)),
            ),
          );
          setShowTransferForm(true);
          return;
        }
        setTransferFormActivity(undefined);
        setShowTransferForm(false);
        setEditingActivity(row);
        setShowForm(true);
      },
      [accountById],
    );
    const handleDeleteRow = useCallback((row: TransactionRowVM) => {
      const activityType = getEffectiveCashActivityType(row.activity);
      setDeletingIds([row.activity.id]);
      setDeletePreview({
        activityType,
        amount: row.activity.amount ?? null,
        currency: row.activity.currency,
      });
    }, []);
    const handleLinkTransfer = useCallback((row: TransactionRowVM) => {
      setTransferMatchDialog({ open: true, mode: "link", row });
    }, []);
    const handleUnlinkTransfer = useCallback((row: TransactionRowVM) => {
      setTransferMatchDialog({ open: true, mode: "unlink", row });
    }, []);

    const handleToggleRow = useCallback((id: string) => {
      setSelectedRowIds((prev) => {
        const next = new Set(prev);
        if (next.has(id)) next.delete(id);
        else next.add(id);
        return next;
      });
    }, []);

    const allVisibleSelected =
      rows.length > 0 && rows.every((r) => selectedRowIds.has(r.activity.id));
    const someVisibleSelected =
      rows.some((r) => selectedRowIds.has(r.activity.id)) && !allVisibleSelected;

    const daySelectionState = useCallback(
      (group: TransactionDayGroup): boolean | "indeterminate" => {
        const selected = group.items.filter((r) => selectedRowIds.has(r.activity.id)).length;
        if (selected === 0) return false;
        return selected === group.items.length ? true : "indeterminate";
      },
      [selectedRowIds],
    );

    const handleToggleDay = useCallback((group: TransactionDayGroup) => {
      setSelectedRowIds((prev) => {
        const next = new Set(prev);
        const allSelected = group.items.every((r) => next.has(r.activity.id));
        group.items.forEach((r) =>
          allSelected ? next.delete(r.activity.id) : next.add(r.activity.id),
        );
        return next;
      });
    }, []);

    const toggleSelectAllVisible = () => {
      setSelectedRowIds((prev) => {
        const next = new Set(prev);
        if (allVisibleSelected) rows.forEach((r) => next.delete(r.activity.id));
        else rows.forEach((r) => next.add(r.activity.id));
        return next;
      });
    };

    const handleBulkDelete = () => {
      setDeletingIds(Array.from(selectedRowIds));
      setDeletePreview(undefined);
    };

    const typeOptions = useMemo<FilterOption[]>(
      () =>
        CASH_ACTIVITY_TYPES.map((type) => ({
          value: type,
          label: localizeActivityTypeName(t, type),
        })),
      [t],
    );
    const accountOptions = useMemo<FilterOption[]>(
      () => spendingAccounts.map((a) => ({ value: a.id, label: a.name })),
      [spendingAccounts],
    );
    const categoryOptions = useMemo<FilterOption[]>(
      () =>
        topLevelCategories.map((c) => ({
          value: c.id,
          label: getCategoryLabel(t, c.taxonomyId, c.id, c.name),
        })),
      [topLevelCategories, t],
    );
    const subcategoryOptions = useMemo<FilterOption[]>(
      () =>
        subcategoriesForFilter.map((c) => {
          const parent = c.parentId ? allCategories.get(c.parentId) : null;
          return {
            value: c.id,
            label: parent
              ? `${getCategoryLabel(t, parent.taxonomyId, parent.id, parent.name)} / ${getCategoryLabel(t, c.taxonomyId, c.id, c.name)}`
              : getCategoryLabel(t, c.taxonomyId, c.id, c.name),
          };
        }),
      [subcategoriesForFilter, allCategories, t],
    );
    const eventOptions = useMemo<FilterOption[]>(
      () => events.map((e) => ({ value: e.id, label: e.name })),
      [events],
    );

    const handleCategoriesChange = useCallback(
      (next: Set<string>) => {
        setSelectedCategories(next);
        setSelectedSubcategories((prev) => {
          const drop = new Set<string>();
          prev.forEach((id) => {
            const cat = allCategories.get(id);
            if (!cat?.parentId || !next.has(cat.parentId)) drop.add(id);
          });
          if (drop.size === 0) return prev;
          const out = new Set(prev);
          drop.forEach((id) => out.delete(id));
          return out;
        });
      },
      [allCategories],
    );

    const openAddForm = useCallback(() => {
      setEditingActivity(undefined);
      setShowForm(true);
    }, []);

    useImperativeHandle(ref, () => ({ openAddForm }), [openAddForm]);

    const isRefreshing = isFetching && !isFetchingNextPage;

    /**
     * Both layouts render the same day-grouped sequence, so they share one flat
     * item list and one virtualizer; only one of them is ever mounted.
     */
    const listItems = useMemo(
      () => flattenDayGroups(dayGroups, (row) => row.activity.id),
      [dayGroups],
    );

    // Neither layout owns its scroll box — the table scrolls with the page, the
    // card list scrolls inside its swipeable pane — so both sit below a filter
    // bar whose height the virtualizer has to offset by.
    const { listRef, scrollElement, scrollMargin } = useVirtualScrollContainer();
    const [tableBox, setTableBox] = useState<HTMLDivElement | null>(null);
    const [tableElement, setTableElement] = useState<HTMLTableElement | null>(null);
    const scrollsSideways = useHorizontalOverflow(tableBox, tableElement);

    /**
     * Keyed by activity rather than index, so a row keeps its measured height
     * when a page loads above it or a filter reorders the list. The layout is
     * part of the identity because a card and a table row are not the same
     * height; changing the key also remounts the row, which is what makes it
     * re-measure — `measureElement` is a stable callback ref, so React never
     * re-runs it for a row that merely re-rendered.
     */
    const getItemKey = useCallback(
      (index: number) => `${isMobile ? "card" : "row"}:${listItems[index]?.key ?? index}`,
      [listItems, isMobile],
    );

    const virtualizer = useVirtualizer({
      count: listItems.length,
      getScrollElement: () => scrollElement,
      observeElementOffset: observeCurrentScrollOffset,
      estimateSize: (index) => {
        const isHeader = listItems[index]?.kind === "header";
        if (isMobile) return isHeader ? MOBILE_HEADING_HEIGHT : MOBILE_ROW_HEIGHT;
        return isHeader ? ROW_HEIGHT_HEADER : ROW_HEIGHT;
      },
      getItemKey,
      overscan: OVERSCAN,
      scrollMargin,
    });

    const virtualItems = virtualizer.getVirtualItems();
    const totalSize = virtualizer.getTotalSize();
    // `start`/`end` are offsets within the scroll port, which begins above the
    // list; the list positions its own rows from zero.
    const firstItemStart = virtualItems.length ? virtualItems[0].start - scrollMargin : 0;
    const lastItemEnd = virtualItems.length
      ? virtualItems[virtualItems.length - 1].end - scrollMargin
      : 0;

    const loadMoreTrigger =
      hasNextPage || isFetchingNextPage ? (
        <InfiniteScrollTrigger
          onLoadMore={fetchNextPage}
          hasNextPage={hasNextPage}
          isFetching={isFetching}
          isFetchingNextPage={isFetchingNextPage}
          hasLoadMoreError={isFetchNextPageError}
        />
      ) : null;

    const sharedRowProps = (r: TransactionRowVM) => {
      const eventId = r.activity.eventId ?? null;
      const ev = eventId ? eventsById.get(eventId) : null;
      return {
        row: r,
        account: accountById.get(r.activity.accountId),
        event: ev ?? null,
        eventTypeColor: ev ? (eventTypeById.get(ev.eventTypeId)?.color ?? null) : null,
        appTimezone,
        showAccount,
        showBankDescription: listDisplay.bankDescription,
        isSelected: selectedRowIds.has(r.activity.id),
        onToggleSelect: handleToggleRow,
        onSavingChange: (categoryId: string | null) =>
          savingMutation.mutate({ row: r, categoryId }),
        onAssignCategory: handleAssignCategory,
        onClearCategory: handleClearCategory,
        onSetEvent: handleSetEvent,
        onSetPayee: handleSetPayee,
        onResumePayee: handleResumePayee,
        onMarkReimbursement: (row: TransactionRowVM) => markReimbursementMutation.mutate(row),
        onEditSplits: setSplittingActivity,
        onEdit: handleEditRow,
        onDuplicate: handleDuplicate,
        onDelete: handleDeleteRow,
        onLinkTransfer: handleLinkTransfer,
        onUnlinkTransfer: handleUnlinkTransfer,
        onLoanPayment: setLoanPaymentRow,
        onApprove: (row: TransactionRowVM) => approveRows([row]),
      };
    };

    /**
     * The phone rows. Each is positioned by the virtualizer, so the wrapper is
     * what gets measured and what carries the offset.
     */
    const renderPhoneRows = () =>
      virtualItems.map((virtualItem) => {
        const item = listItems[virtualItem.index];
        if (!item) return null;
        return (
          <div
            key={virtualItem.key}
            data-index={virtualItem.index}
            ref={virtualizer.measureElement}
            className="absolute start-0 top-0 w-full"
            style={{ transform: `translateY(${virtualItem.start - scrollMargin}px)` }}
          >
            {item.kind === "header" ? (
              <TransactionDayHeading
                group={item.group}
                appTimezone={appTimezone}
                isFirst={virtualItem.index === 0}
                isPartial={hasNextPage === true && item.isLastGroup}
              />
            ) : (
              <TransactionCard
                {...sharedRowProps(item.item)}
                showBalance={showBalance}
                selectionMode={selectionMode}
                onStartSelecting={startSelecting}
                isFirstOfDay={listItems[virtualItem.index - 1]?.kind === "header"}
                isLastOfDay={listItems[virtualItem.index + 1]?.kind !== "row"}
              />
            )}
          </div>
        );
      });

    /**
     * Day headers are interleaved into the table body. The trailing group is
     * marked partial while more pages are pending — its count and net would
     * otherwise describe only the rows fetched so far.
     *
     * A table row cannot be wrapped in a positioned element without breaking
     * column alignment, so the off-screen rows are stood in for by a spacer row
     * at each end and the real rows stay in normal table flow.
     */
    const renderGroupedRows = () => (
      <>
        {firstItemStart > 0 && (
          <TableRow aria-hidden className="hover:bg-transparent">
            <TableCell colSpan={columnCount} className="p-0" style={{ height: firstItemStart }} />
          </TableRow>
        )}
        {virtualItems.map((virtualItem) => {
          const item = listItems[virtualItem.index];
          if (!item) return null;
          return item.kind === "header" ? (
            <TransactionDayHeader
              key={virtualItem.key}
              ref={virtualizer.measureElement}
              data-index={virtualItem.index}
              group={item.group}
              appTimezone={appTimezone}
              selectionState={daySelectionState(item.group)}
              onToggleDay={handleToggleDay}
              isPartial={hasNextPage === true && item.isLastGroup}
              columns={visibleColumns}
            />
          ) : (
            <TransactionRow
              key={virtualItem.key}
              ref={virtualizer.measureElement}
              data-index={virtualItem.index}
              columns={visibleColumns}
              {...sharedRowProps(item.item)}
            />
          );
        })}
        {totalSize - lastItemEnd > 0 && (
          <TableRow aria-hidden className="hover:bg-transparent">
            <TableCell
              colSpan={columnCount}
              className="p-0"
              style={{ height: totalSize - lastItemEnd }}
            />
          </TableRow>
        )}
      </>
    );

    const editingActivityForForm = useMemo(() => {
      if (!editingActivity) return undefined;
      const a = editingActivity.activity;
      const c = editingActivity.category;
      return c
        ? {
            ...a,
            categoryAssignmentId: c.assignmentId,
            categoryTaxonomyId: c.taxonomyId,
            categoryId: c.id,
          }
        : a;
    }, [editingActivity]);

    const bulkActions = {
      selectedCount: selectedRowIds.size,
      categoryScope: bulkCategoryScope,
      onCategorize: handleBulkCategorize,
      onTagEvent: handleBulkSetEvent,
      onSetPayee: (payee: PayeeValue | null) => {
        const ids = bulkPayeeIds();
        // "No payee" can be undone: each row gets back the payee and
        // the source it had.
        const cleared = payee ? undefined : clearedPayees(ids);
        return handleBulkPayee(
          (changed) => handleSetPayee(changed, payee),
          ids,
          cleared && (() => restoreCleared(cleared)),
        );
      },
      onResumePayee:
        handPayees.length > 0
          ? () =>
              handleBulkPayee(
                handleResumePayee,
                handPayees.map((link) => link.activityId),
                () => void handleRestorePayees(handPayees),
              )
          : undefined,
      onDelete: handleBulkDelete,
      reviewCount: selectedReviewRows.length,
      onApprove: () => approveRows(selectedReviewRows),
    };

    return (
      <div className="space-y-4">
        <TransactionsFilterBar
          searchInput={searchInput}
          onSearchInputChange={setSearchInput}
          statusFilter={statusFilter}
          onStatusFilterChange={setStatusFilter}
          dateRange={dateRange}
          onDateRangeChange={setDateRange}
          selectedAccounts={selectedAccounts}
          onAccountsChange={setSelectedAccounts}
          selectedTypes={selectedTypes}
          onTypesChange={setSelectedTypes}
          selectedCategories={selectedCategories}
          onCategoriesChange={handleCategoriesChange}
          selectedSubcategories={selectedSubcategories}
          onSubcategoriesChange={setSelectedSubcategories}
          selectedEvents={selectedEvents}
          onEventsChange={setSelectedEvents}
          selectedPayees={selectedPayees}
          onPayeesChange={setSelectedPayees}
          selectedFlows={selectedFlows}
          onFlowsChange={setSelectedFlows}
          payeeOptions={payeeOptions}
          amountRange={amountRange}
          onAmountRangeChange={setAmountRange}
          baseCurrency={settings?.baseCurrency ?? "USD"}
          accountOptions={accountOptions}
          typeOptions={typeOptions}
          categoryOptions={categoryOptions}
          subcategoryOptions={subcategoryOptions}
          eventOptions={eventOptions}
          hasEvents={events.length > 0}
          filtersActive={filtersActive}
          onClearAll={clearAllFilters}
          visibleCount={rows.length}
          totalCount={totalCount}
          selectedNet={selectedNet}
          filteredNet={filteredNet}
          isRefreshing={isRefreshing}
          isMobile={isMobile}
          displayOptions={displayOptions}
          selection={{
            active: selectionMode,
            disabled: rows.length === 0,
            onToggle: () => (selectionMode ? exitSelectionMode() : setSelectionMode(true)),
          }}
          // The grid's pager shows its own count.
          showCount={!showGrid}
          singleAccount={!!accountId}
          endControl={
            accountId ? (
              action
            ) : isCompactTableViewport ? undefined : (
              <ActivityViewModeToggle
                value={viewMode}
                onChange={(mode) => {
                  setViewMode(mode);
                  // The list's checked rows mean nothing in the grid, which has
                  // its own selection.
                  setSelectedRowIds(new Set());
                }}
                testId="spending-edit-mode-toggle"
              />
            )
          }
        />

        {!isMobile && !showGrid && selectedRowIds.size > 0 && (
          <TransactionsBulkBar {...bulkActions} onClearSelection={clearSelection} />
        )}

        {isLoading ? (
          // Below an account's chart the list keeps a screen's height while a
          // filter loads: a shorter page would pull the scroll position up.
          <div className={cn("space-y-2", accountId && "min-h-dvh")}>
            <Skeleton className="h-12" />
            <Skeleton className="h-12" />
            <Skeleton className="h-12" />
          </div>
        ) : isError && !isFetchNextPageError ? (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Icons.AlertTriangle />
              </EmptyMedia>
              <EmptyTitle>{t("spending:txTab.loadErrorTitle")}</EmptyTitle>
              <EmptyDescription>
                {error?.message ?? t("spending:txTab.tryRefreshing")}
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline" onClick={() => void refetch()}>
                {t("common:retry")}
              </Button>
            </EmptyContent>
          </Empty>
        ) : showGrid ? (
          <SpendingActivityDataGrid
            onSetPayee={handleSetPayee}
            onResumePayee={handleResumePayee}
            onRestorePayees={handleRestorePayees}
            onRestoreCleared={restoreCleared}
            items={gridPage.items}
            accounts={spendingAccounts}
            categories={allCategories}
            sorting={gridSorting}
            onSortingChange={setGridSorting}
            pageIndex={gridPageIndex}
            pageSize={gridPageSize}
            pageCount={gridPage.pageCount}
            totalRowCount={gridPage.totalCount}
            isFetching={gridPage.isFetching}
            onPageChange={setGridPageIndex}
            onPageSizeChange={(size) => {
              setGridPageSize(size);
              setGridPageIndex(0);
            }}
            onRefetch={gridPage.refetch}
            onEdit={handleEditRow}
            onEditSplits={setSplittingActivity}
            onMarkReimbursement={(row) => markReimbursementMutation.mutate(row)}
            onDuplicateTransfer={handleDuplicate}
            onLinkTransfer={handleLinkTransfer}
            onUnlinkTransfer={handleUnlinkTransfer}
            onLoanPayment={setLoanPaymentRow}
          />
        ) : rows.length === 0 ? (
          <Empty>
            <EmptyHeader>
              <EmptyMedia variant="icon">
                <Icons.Activity />
              </EmptyMedia>
              <EmptyTitle>{t("spending:txTab.noTransactions")}</EmptyTitle>
              <EmptyDescription>
                {filtersActive ? t("spending:txTab.noMatchFilters") : t("spending:txTab.addFirst")}
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              {filtersActive ? (
                <Button variant="outline" onClick={clearAllFilters}>
                  {t("spending:txTab.clearFilters")}
                </Button>
              ) : (
                <div className="flex flex-wrap items-center justify-center gap-3">
                  <Button onClick={openAddForm}>
                    <Icons.Plus className="me-2 h-4 w-4" aria-hidden="true" />
                    {t("spending:txTab.addTransaction")}
                  </Button>
                  {accountId && (
                    <Link
                      to={`/import?account=${accountId}`}
                      className={buttonVariants({ variant: "outline" })}
                    >
                      <Icons.Import className="me-2 h-4 w-4" aria-hidden="true" />
                      {t("activity:page.import_from_csv")}
                    </Link>
                  )}
                </div>
              )}
            </EmptyContent>
          </Empty>
        ) : isMobile ? (
          <div className="spending-activity-list space-y-2">
            {action && <div className="flex h-8 items-center px-1">{action}</div>}
            {/* `overflow-anchor: none` keeps the browser from picking a row
                inside here as its scroll anchor: rows are recycled as you
                scroll, and re-anchoring to one that just changed height fights
                the virtualizer. */}
            <div
              ref={listRef}
              className="relative w-full"
              style={{ height: totalSize, overflowAnchor: "none" }}
            >
              <PhoneListCards
                virtualizer={virtualizer}
                items={listItems}
                scrollMargin={scrollMargin}
              />
              {renderPhoneRows()}
            </div>
            {loadMoreTrigger && <div className="flex justify-center pt-1">{loadMoreTrigger}</div>}
            {selectionMode && (
              <TransactionsPhoneBulkBar
                {...bulkActions}
                net={selectedNet}
                onDone={exitSelectionMode}
                allSelected={allVisibleSelected}
                onToggleSelectAll={toggleSelectAllVisible}
              />
            )}
          </div>
        ) : (
          // Row checkboxes show on hover or focus until something is selected,
          // then on every row; `data-selecting` is what switches them on.
          <Card
            ref={setTableBox}
            data-virtual-scroll-parent
            className={cn("group/list", scrollsSideways ? "overflow-auto" : "overflow-clip")}
            data-selecting={selectedRowIds.size > 0 || undefined}
            style={{ overflowAnchor: "none" }}
          >
            <Table ref={setTableElement} containerClassName="overflow-visible">
              <TableHeader
                className={cn(
                  "bg-card sticky top-0 z-10 [&_th]:shadow-[inset_0_-1px_0_var(--color-border)] [&_tr]:border-b-0",
                  !scrollsSideways &&
                    "supports-[overflow:clip]:top-[var(--page-header-height,0px)] [@media(width>1024px)]:top-[var(--page-header-height,0px)]",
                )}
              >
                <TableRow>
                  {/* Select-all stays visible: with the row boxes hidden at
                      rest, it is what shows the list can be selected. */}
                  <TableHead className="w-10 px-3">
                    <Checkbox
                      checked={allVisibleSelected}
                      indeterminate={!allVisibleSelected && someVisibleSelected}
                      onCheckedChange={toggleSelectAllVisible}
                      aria-label={
                        allVisibleSelected
                          ? t("spending:txTab.deselectAllVisible")
                          : t("spending:txTab.selectAllVisible")
                      }
                    />
                  </TableHead>
                  {visibleColumns.map((id) => (
                    <TableHead key={id} className={COLUMN_HEAD_CLASS[id]}>
                      {table.getColumn(id)?.columnDef.meta?.label}
                    </TableHead>
                  ))}
                  <TableHead className="w-10 px-1 text-center">
                    <ColumnsPanel
                      table={table}
                      trigger={
                        <Button
                          variant="outline"
                          size="icon-xs"
                          className="rounded-lg"
                          title={t("ui:dataTable.columns")}
                          aria-label={t("ui:dataTable.columns")}
                        >
                          <Icons.Settings2 className="h-4 w-4" />
                        </Button>
                      }
                      columnIds={columnIds}
                      getLabel={(column) => column.columnDef.meta?.label ?? column.id}
                      hasCustomColumnOrder={hasCustomColumnOrder}
                      cellOptions={{ label: t("spending:txTab.nameNotes"), options: nameOptions }}
                    />
                  </TableHead>
                </TableRow>
              </TableHeader>
              {/* The ref goes on the body, not the table: the virtualizer's
                  origin has to be where the rows start, below the header. */}
              <TableBody ref={listRef}>{renderGroupedRows()}</TableBody>
            </Table>

            {loadMoreTrigger && (
              <div className="border-border flex items-center justify-center border-t p-3">
                {loadMoreTrigger}
              </div>
            )}
          </Card>
        )}

        <CashActivityForm
          open={showForm}
          onOpenChange={setShowForm}
          activity={editingActivityForForm}
          defaultAccountId={accountId}
          onTransferClick={handleTransferClick}
          onSaved={(activityId, { category, payee }) => {
            if (category) void offerCategory(activityId, category);
            if (payee) void offerPayee(activityId);
          }}
          onLinkTransfer={(counterpartId, saved) =>
            editingActivity &&
            setTransferMatchDialog({
              open: true,
              mode: "link",
              row: editingActivity,
              counterpartId,
              saved,
            })
          }
        />

        {followUps}

        <SplitTransactionSheet
          open={!!splittingActivity}
          row={splittingActivity}
          categories={allCategories}
          isSaving={
            replaceSplitsMutation.isPending ||
            clearSplitsMutation.isPending ||
            bulkAssignMutation.isPending
          }
          onOpenChange={(open) => {
            if (!open) setSplittingActivity(null);
          }}
          onSave={handleSaveSplits}
          onClear={handleClearSplits}
          onReplace={handleReplaceSplitsWithCategory}
        />

        {showTransferForm &&
          (isMobile ? (
            <MobileActivityForm
              accounts={transferFormAccounts}
              transferAccounts={transferFormAccounts}
              activity={transferFormActivity}
              open={showTransferForm}
              onClose={handleTransferFormClose}
              startOnDetails
              allowedTypes={LEDGER_CHANGE_TYPES}
            />
          ) : (
            <ActivityForm
              accounts={transferFormAccounts}
              transferAccounts={transferFormAccounts}
              activity={transferFormActivity}
              open={showTransferForm}
              onClose={handleTransferFormClose}
              hidePicker
              allowedTypes={LEDGER_CHANGE_TYPES}
            />
          ))}

        <DeleteTransactionsDialog
          open={!!deletingIds && deletingIds.length > 0}
          count={deletingIds?.length ?? 0}
          preview={deletePreview}
          isPending={deleteMutation.isPending}
          onCancel={() => {
            setDeletingIds(null);
            setDeletePreview(undefined);
          }}
          onConfirm={() => deletingIds && deleteMutation.mutate(deletingIds)}
        />

        <TransferMatchDialog
          open={transferMatchDialog.open}
          mode={transferMatchDialog.mode}
          sourceActivity={transferMatchDialog.saved ?? transferMatchDialog.row?.activity}
          counterpartId={transferMatchDialog.counterpartId}
          accounts={accounts}
          onOpenChange={(open) =>
            setTransferMatchDialog((prev) => ({
              ...prev,
              open,
              row: open ? prev.row : null,
              saved: open ? prev.saved : undefined,
            }))
          }
          onComplete={refetch}
        />

        {loanPaymentRow && (
          <ActivityLoanPaymentSheet
            open
            activity={loanPaymentRow.activity}
            onOpenChange={(open) => !open && setLoanPaymentRow(null)}
            onChanged={refetch}
          />
        )}
      </div>
    );
  },
);
