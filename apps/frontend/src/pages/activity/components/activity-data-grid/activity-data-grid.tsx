import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useSettingsContext } from "@/lib/settings-provider";
import type { Account, ActivityDetails } from "@/lib/types";
import { useAssets } from "@/pages/asset/hooks/use-assets";
import type { SortingState, Updater, VisibilityState } from "@tanstack/react-table";
import { DataGrid, useDataGrid, type SymbolSearchResult, type UpdateCell } from "@wealthfolio/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { resolveSymbolQuote } from "@/adapters";
import { CreateCustomAssetDialog } from "@/components/create-custom-asset-dialog";
import { ActivityStatus, ActivityType } from "@/lib/constants";
import { isManualSearchResult, quoteModeFromSearchResult } from "@/lib/asset-utils";
import { generateId } from "@/lib/id";
import { LinkTransferModal } from "../link-transfer-modal";
import { TransferMatchDialog } from "../transfer-match-dialog";
import { isSameAccountCashFxConversion, nonCashTransferAssetKey } from "../transfer-link-utils";
import { ActivityDeleteModal } from "../activity-delete-modal";
import { useActivityMutations } from "../../hooks/use-activity-mutations";
import { isConversionActivity } from "../../utils/conversion-counterpart";
import { buildSameAccountFxDuplicate } from "../../utils/duplicate-fx-transfer";
import { ActivityDataGridPagination } from "./activity-data-grid-pagination";
import { ActivityDataGridToolbar } from "./activity-data-grid-toolbar";
import {
  applyAutomaticFinalAmount,
  applyTransactionUpdate,
  createCurrencyResolver,
  createDraftTransaction,
  hasAutomaticAmount,
  hasUserInstrumentType,
  isPairedInternalCashTransfer,
  partitionReviewRowsForApproval,
  requiresTransferPairEditor,
  TRACKED_FIELDS,
  valuesAreEqual,
  withNewPairPartners,
} from "./activity-utils";
import { isPendingReview, toLocalTransaction, type LocalTransaction } from "./types";
import { useActivityColumns } from "./use-activity-columns";
import { generateTempActivityId, useActivityGridState } from "./use-activity-grid-state";
import { useGridColumnLayout } from "./use-grid-column-layout";
import { useSaveActivities } from "./use-save-activities";

interface ActivityDataGridProps {
  accounts: Account[];
  transferMatchAccounts?: Account[];
  activities: ActivityDetails[];
  onRefetch: () => Promise<unknown>;
  onEditActivity: (activity: ActivityDetails) => void;
  sorting: SortingState;
  onSortingChange: (updater: Updater<SortingState>) => void;
  // Pagination props
  pageIndex: number;
  pageSize: number;
  pageCount: number;
  totalRowCount: number;
  isFetching: boolean;
  onPageChange: (pageIndex: number) => void;
  onPageSizeChange: (pageSize: number) => void;
}

function canUseResolvedCurrency(result: SymbolSearchResult): boolean {
  if (result.isExisting || isManualSearchResult(result)) {
    return false;
  }
  return true;
}

const ACTIVITY_GRID_COLUMN_VISIBILITY_KEY = "activity-datagrid-column-visibility";

const ACTIVITY_GRID_COLUMN_ORDER_KEY = "activity-datagrid-column-order";

const DEFAULT_COLUMN_VISIBILITY: VisibilityState = {
  subtype: true,
  isExternal: true,
  instrumentType: false,
  activityStatus: false,
};

/**
 * Activity data grid component with inline editing, bulk operations, and optimistic updates
 */
export function ActivityDataGrid({
  accounts,
  transferMatchAccounts,
  activities,
  onRefetch,
  onEditActivity,
  sorting,
  onSortingChange,
  pageIndex,
  pageSize,
  pageCount,
  totalRowCount,
  isFetching,
  onPageChange,
  onPageSizeChange,
}: ActivityDataGridProps) {
  const { t } = useTranslation();

  // State management
  const {
    localTransactions,
    setLocalTransactions,
    dirtyTransactionIds,
    pendingDeleteIds,
    hasUnsavedChanges,
    changesSummary,
    markDirtyBatch,
    markForDeletion,
    markForDeletionBatch,
    resetChangeState,
  } = useActivityGridState({ activities });

  // Persist column visibility preferences.
  const [columnVisibility, setColumnVisibility] = usePersistentState<VisibilityState>(
    ACTIVITY_GRID_COLUMN_VISIBILITY_KEY,
    DEFAULT_COLUMN_VISIBILITY,
  );

  const { assets } = useAssets();
  const { settings } = useSettingsContext();

  // Derived values - use app base currency as the ultimate fallback
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const fallbackCurrency = baseCurrency;
  const timezone = settings?.timezone;

  const accountLookup = useMemo(
    () => new Map(accounts.map((account) => [account.id, account])),
    [accounts],
  );

  const assetCurrencyLookup = useMemo(() => {
    const entries = new Map<string, string>();
    assets.forEach((asset) => {
      if (!asset.quoteCcy) return;
      const displayKey = asset.displayCode?.trim().toUpperCase();
      const symbolKey = asset.instrumentSymbol?.trim().toUpperCase();
      const idKey = asset.id?.trim().toUpperCase();
      if (displayKey) entries.set(displayKey, asset.quoteCcy);
      if (symbolKey && symbolKey !== displayKey) entries.set(symbolKey, asset.quoteCcy);
      if (idKey) entries.set(idKey, asset.quoteCcy);
    });
    return entries;
  }, [assets]);

  const resolveTransactionCurrency = useMemo(
    () => createCurrencyResolver(assetCurrencyLookup, fallbackCurrency),
    [assetCurrencyLookup, fallbackCurrency],
  );

  // Currency lookup for dirty transactions (single pass)
  const dirtyCurrencyLookup = useMemo(() => {
    const lookup = new Map<string, string>();
    for (const transaction of localTransactions) {
      const isDirtyOrNew = dirtyTransactionIds.has(transaction.id) || transaction.isNew;
      if (!isDirtyOrNew) continue;

      const resolved =
        transaction.currency ??
        resolveTransactionCurrency(transaction) ??
        transaction.accountCurrency ??
        fallbackCurrency;
      if (resolved) {
        lookup.set(transaction.id, resolved);
      }
    }
    return lookup;
  }, [dirtyTransactionIds, fallbackCurrency, localTransactions, resolveTransactionCurrency]);

  const {
    duplicateActivityMutation,
    linkTransferActivitiesMutation,
    unlinkTransferActivitiesMutation,
  } = useActivityMutations();

  // Row operations
  const handleDuplicate = useCallback(
    async (activity: ActivityDetails) => {
      if (
        activity.sourceGroupId &&
        localTransactions.some(
          (row) =>
            row.sourceGroupId === activity.sourceGroupId &&
            (dirtyTransactionIds.has(row.id) || pendingDeleteIds.has(row.id)),
        )
      ) {
        toast({ title: t("activity:datagrid.save_edits_first"), variant: "destructive" });
        return;
      }
      // A conversion is duplicated whole and saved at once, as the list's
      // Duplicate does: its two rows are written together.
      if (isConversionActivity(activity)) {
        duplicateActivityMutation.mutate(activity);
        return;
      }
      const now = new Date().toISOString();
      const source = toLocalTransaction(activity);
      try {
        const exchange = await buildSameAccountFxDuplicate(activity);
        if (exchange) {
          const duplicates = exchange.map((leg): LocalTransaction => ({
            ...source,
            id: generateTempActivityId(),
            idempotencyKey: leg.idempotencyKey,
            sourceGroupId: leg.sourceGroupId,
            activityType: leg.activityType,
            date: leg.activityDate.toISOString(),
            createdAt: now,
            updatedAt: now,
            isNew: true,
            status: ActivityStatus.POSTED,
            needsReview: false,
            amount: leg.amount ?? null,
            currency: leg.currency,
            fee: leg.fee ?? null,
            tax: leg.tax,
            fxRate: leg.fxRate,
            comment: leg.comment ?? undefined,
            description: leg.description,
            assetId: "",
            assetSymbol: "CASH",
            isExternal: false,
            metadata: leg.metadata,
            _amountEdited: true,
          }));
          setLocalTransactions((prev) => [...duplicates, ...prev]);
          markDirtyBatch(duplicates.map((row) => row.id));
          return;
        }
      } catch {
        toast({ title: t("activity:datagrid.duplicate_transfer_failed"), variant: "destructive" });
        return;
      }
      const duplicated: LocalTransaction = {
        ...source,
        id: generateTempActivityId(),
        date: now,
        createdAt: now,
        updatedAt: now,
        isNew: true,
        idempotencyKey: generateId("manual-duplicate"),
        sourceGroupId: undefined,
        // The copied amount is sent, unless the row derives it (a trade's total)
        // and nobody typed another one.
        _amountEdited:
          source._amountEdited === true || !hasAutomaticAmount(source.activityType, source.subtype),
      };
      setLocalTransactions((prev) => [duplicated, ...prev]);
      markDirtyBatch([duplicated.id]);
    },
    [
      markDirtyBatch,
      setLocalTransactions,
      localTransactions,
      dirtyTransactionIds,
      pendingDeleteIds,
      duplicateActivityMutation,
      t,
    ],
  );

  const [pendingDeleteActivity, setPendingDeleteActivity] = useState<ActivityDetails | null>(null);
  const [rowTransferDialog, setRowTransferDialog] = useState<{
    open: boolean;
    mode: "link" | "unlink";
    activity: ActivityDetails | null;
  }>({ open: false, mode: "link", activity: null });

  const executePairedDelete = useCallback(
    (activity: ActivityDetails) => {
      const source = toLocalTransaction(activity);
      markForDeletion(activity.id, !!source.isNew);
      const counterpart = localTransactions.find(
        (t) => t.sourceGroupId === activity.sourceGroupId && t.id !== activity.id,
      );
      if (counterpart) {
        markForDeletion(counterpart.id, !!counterpart.isNew);
      }
    },
    [markForDeletion, localTransactions],
  );

  const handleDelete = useCallback(
    (activity: ActivityDetails) => {
      if (activity.sourceGroupId) {
        setPendingDeleteActivity(activity);
      } else {
        const source = toLocalTransaction(activity);
        markForDeletion(activity.id, !!source.isNew);
      }
    },
    [markForDeletion],
  );

  const handleRowLinkTransfer = useCallback(
    (activity: ActivityDetails) => {
      if ((activity as LocalTransaction).isNew || dirtyTransactionIds.has(activity.id)) {
        toast({
          title: t("activity:datagrid.save_edits_first"),
          description: t("activity:datagrid.save_before_link"),
          variant: "destructive",
        });
        return;
      }
      setRowTransferDialog({ open: true, mode: "link", activity });
    },
    [dirtyTransactionIds, t],
  );

  const handleRowUnlinkTransfer = useCallback(
    (activity: ActivityDetails) => {
      if ((activity as LocalTransaction).isNew || dirtyTransactionIds.has(activity.id)) {
        toast({
          title: t("activity:datagrid.save_edits_first"),
          description: t("activity:datagrid.save_before_unlink"),
          variant: "destructive",
        });
        return;
      }
      setRowTransferDialog({ open: true, mode: "unlink", activity });
    },
    [dirtyTransactionIds, t],
  );

  // Race condition guard for async quote resolution
  const latestResolveRequestId = useRef(0);

  // Rows as last rendered, so a quote lookup can find its row by id: Add row
  // shifts every row index while the lookup is pending.
  const localTransactionsRef = useRef(localTransactions);
  useEffect(() => {
    localTransactionsRef.current = localTransactions;
  }, [localTransactions]);

  // Custom asset dialog state
  const [customAssetDialog, setCustomAssetDialog] = useState<{
    open: boolean;
    rowIndex: number;
    symbol: string;
  }>({ open: false, rowIndex: -1, symbol: "" });

  // Handle symbol selection to capture exchangeMic, currency, and asset metadata from search result
  const handleSymbolSelect = useCallback(
    (rowIndex: number, result: SymbolSearchResult) => {
      latestResolveRequestId.current += 1;
      const requestId = latestResolveRequestId.current;

      // Currency fallback: search result (from exchange) → account → base
      const provisionalCurrency = result.currency;
      const canonicalSymbol = (result.canonicalSymbol || result.symbol).trim().toUpperCase();
      const canonicalExchangeMic = result.canonicalExchangeMic || result.exchangeMic;
      const rowId = localTransactionsRef.current[rowIndex]?.id;
      let dirtyId: string | undefined;

      setLocalTransactions((prev) => {
        const updated = [...prev];
        if (updated[rowIndex]) {
          const row = updated[rowIndex];
          dirtyId = row.id;
          const currency = provisionalCurrency ?? row.accountCurrency ?? fallbackCurrency;
          // A pick sets the currency and instrument type the amount rounds by.
          updated[rowIndex] = applyAutomaticFinalAmount({
            ...row,
            assetSymbol: canonicalSymbol,
            exchangeMic: canonicalExchangeMic,
            assetQuoteMode: quoteModeFromSearchResult(result),
            currency,
            instrumentType: result.quoteType,
            pendingAssetId: result.existingAssetId,
            // Capture asset metadata for custom assets
            pendingAssetName: result.longName,
            pendingAssetKind: result.assetKind,
            pendingQuoteCcy: result.currency,
            pendingInstrumentType: result.quoteType,
            pendingProviderId: result.providerId,
            pendingProviderSymbol: result.providerSymbol,
            _instrumentTypeFromPick: true,
          });
        }
        return updated;
      });
      if (dirtyId) {
        markDirtyBatch([dirtyId]);
      }

      // Resolve quote to confirm currency and get latest price
      if (result.dataSource !== "MANUAL") {
        const shouldUseResolvedCurrency = canUseResolvedCurrency(result);
        resolveSymbolQuote(
          canonicalSymbol,
          canonicalExchangeMic,
          result.quoteType,
          result.providerId,
          result.currency,
          result.providerSymbol,
        ).then((resolved) => {
          if (requestId !== latestResolveRequestId.current) return;
          if (!resolved) return;

          let didUpdate = false;
          let updatedRowId: string | undefined;

          setLocalTransactions((prev) => {
            const index = prev.findIndex((row) => row.id === rowId);
            const row = prev[index];
            // Skip a row that is gone or now holds another symbol, e.g. a pasted one.
            if (row?.assetSymbol !== canonicalSymbol) return prev;

            const changes: Partial<LocalTransaction> = {};

            // Update currency from resolved quote only if the user has not edited it since selection.
            if (resolved.currency && shouldUseResolvedCurrency) {
              const confirmedCurrency = resolved.currency.trim();
              if (
                confirmedCurrency &&
                row.currency !== confirmedCurrency &&
                row.currency === (provisionalCurrency ?? row.accountCurrency ?? fallbackCurrency)
              ) {
                changes.currency = confirmedCurrency;
              }
              changes.pendingQuoteCcy = resolved.currency;
            }

            // Set unit price from resolved quote
            if (resolved.price != null) {
              changes.unitPrice = String(resolved.price);
            }

            if (Object.keys(changes).length === 0) return prev;

            didUpdate = true;
            updatedRowId = row.id;
            const updated = [...prev];
            updated[index] = applyAutomaticFinalAmount({ ...row, ...changes });
            return updated;
          });

          if (didUpdate && updatedRowId) {
            markDirtyBatch([updatedRowId]);
          }
        });
      }
    },
    [setLocalTransactions, fallbackCurrency, markDirtyBatch],
  );

  // Handle request to create a custom asset - opens the dialog
  const handleCreateCustomAsset = useCallback((rowIndex: number, symbol: string) => {
    setCustomAssetDialog({ open: true, rowIndex, symbol });
  }, []);

  // Handle custom asset created from dialog
  const handleCustomAssetCreated = useCallback(
    (result: SymbolSearchResult) => {
      const { rowIndex } = customAssetDialog;
      if (rowIndex < 0) return;

      // Update the transaction with the symbol and asset metadata
      const canonicalSymbol = (result.canonicalSymbol || result.symbol).trim().toUpperCase();
      const canonicalExchangeMic = result.canonicalExchangeMic || result.exchangeMic;
      let dirtyId: string | undefined;
      setLocalTransactions((prev) => {
        const updated = [...prev];
        if (updated[rowIndex]) {
          const row = updated[rowIndex];
          dirtyId = row.id;
          const currency = result.currency ?? row.accountCurrency ?? fallbackCurrency;
          // A pick sets the currency and instrument type the amount rounds by.
          updated[rowIndex] = applyAutomaticFinalAmount({
            ...row,
            assetSymbol: canonicalSymbol,
            exchangeMic: canonicalExchangeMic,
            assetQuoteMode: "MANUAL",
            currency,
            instrumentType: result.quoteType,
            pendingAssetId: result.existingAssetId,
            pendingAssetName: result.longName,
            pendingAssetKind: result.assetKind,
            pendingQuoteCcy: result.currency,
            pendingInstrumentType: result.quoteType,
            pendingProviderId: result.providerId,
            pendingProviderSymbol: result.providerSymbol,
            _instrumentTypeFromPick: true,
          });
        }
        return updated;
      });

      // Mark the transaction as dirty
      if (dirtyId) {
        markDirtyBatch([dirtyId]);
      }

      setCustomAssetDialog({ open: false, rowIndex: -1, symbol: "" });
    },
    [customAssetDialog, setLocalTransactions, fallbackCurrency, markDirtyBatch],
  );

  // Column definitions
  const columns = useActivityColumns({
    accounts,
    onEditActivity: (activity) => {
      if (
        isPairedInternalCashTransfer(toLocalTransaction(activity)) &&
        (dirtyTransactionIds.has(activity.id) ||
          (activity.counterpartActivityId &&
            dirtyTransactionIds.has(activity.counterpartActivityId)))
      ) {
        toast({
          title: t("activity:datagrid.save_edits_first"),
          description: t("activity:datagrid.edit_transfer_pair"),
        });
        return;
      }
      // The form saves both rows of a conversion: grid edits to either would
      // be sent again over what the form saved.
      if (
        isConversionActivity(activity) &&
        localTransactions.some(
          (row) => row.sourceGroupId === activity.sourceGroupId && dirtyTransactionIds.has(row.id),
        )
      ) {
        toast({ title: t("activity:datagrid.save_edits_first") });
        return;
      }
      onEditActivity(activity);
    },
    onDuplicate: handleDuplicate,
    onDelete: handleDelete,
    onLinkTransfer: handleRowLinkTransfer,
    onUnlinkTransfer: handleRowUnlinkTransfer,
    showSubtypeInType: columnVisibility.subtype === false,
    onSymbolSelect: handleSymbolSelect,
    onCreateCustomAsset: handleCreateCustomAsset,
  });

  const columnLayout = useGridColumnLayout(columns, ACTIVITY_GRID_COLUMN_ORDER_KEY);

  // Data change handler - processes changes from the data grid
  const onDataChange = useCallback(
    (
      nextData: LocalTransaction[],
      writtenCells?: ReadonlyMap<number, readonly Omit<UpdateCell, "rowIndex">[]>,
    ) => {
      const previousById = new Map(localTransactions.map((row) => [row.id, row]));
      if (
        nextData.some((row) => {
          const previous = previousById.get(row.id);
          return previous && requiresTransferPairEditor(previous, row);
        })
      ) {
        // This is also the paste/clear entry point. Reject the operation intact
        // instead of applying amounts whose currency change was rejected.
        toast({ description: t("activity:datagrid.edit_transfer_pair") });
        return;
      }
      setLocalTransactions((prev) => {
        const prevById = new Map(prev.map((t) => [t.id, t]));
        const changedIds: string[] = [];

        const normalized = nextData.map((nextRow, rowIndex) => {
          const previous = prevById.get(nextRow.id);
          if (!previous) {
            changedIds.push(nextRow.id);
            return nextRow;
          }

          let updated = previous;
          let changed = false;
          // A row drops an instrument type the user did not set when its symbol
          // changes. A type the edit writes over it is the user's, even when it matches.
          const writesInstrumentType =
            !!nextRow.instrumentType &&
            !hasUserInstrumentType(previous) &&
            writtenCells?.get(rowIndex)?.some((cell) => cell.columnId === "instrumentType");

          for (const field of TRACKED_FIELDS) {
            const prevValue = previous[field];
            const nextValue = nextRow[field];
            if (
              !valuesAreEqual(field, prevValue, nextValue) ||
              (field === "instrumentType" && writesInstrumentType)
            ) {
              updated = applyTransactionUpdate({
                transaction: updated,
                field,
                value: nextValue,
                accountLookup,
                assetCurrencyLookup,
                fallbackCurrency,
                resolveTransactionCurrency,
                timezone,
              });
              changed = true;
            }
          }

          if (!changed) return previous;
          changedIds.push(nextRow.id);
          return updated;
        });

        if (changedIds.length > 0) {
          markDirtyBatch(changedIds);
        }

        return normalized;
      });
    },
    [
      accountLookup,
      assetCurrencyLookup,
      fallbackCurrency,
      localTransactions,
      markDirtyBatch,
      resolveTransactionCurrency,
      setLocalTransactions,
      t,
      timezone,
    ],
  );

  // Add single row at the top
  const onRowAdd = useCallback(() => {
    const draft = createDraftTransaction(accounts, fallbackCurrency);
    setLocalTransactions((prev) => [draft, ...prev]);
    markDirtyBatch([draft.id]);
    return { rowIndex: 0, columnId: "activityType" };
  }, [accounts, fallbackCurrency, markDirtyBatch, setLocalTransactions]);

  // Add multiple rows at the top
  const onRowsAdd = useCallback(
    (count: number) => {
      if (count <= 0) return;
      const drafts = Array.from({ length: count }, () =>
        createDraftTransaction(accounts, fallbackCurrency),
      );
      setLocalTransactions((prev) => [...drafts, ...prev]);
      markDirtyBatch(drafts.map((d) => d.id));
    },
    [accounts, fallbackCurrency, markDirtyBatch, setLocalTransactions],
  );

  // Delete multiple rows
  const onRowsDelete = useCallback(
    (rowsToDelete: LocalTransaction[]) => {
      if (rowsToDelete.length === 0) return;
      markForDeletionBatch(
        withNewPairPartners(rowsToDelete, localTransactions).map((row) => ({
          id: row.id,
          isNew: !!row.isNew,
        })),
      );
    },
    [markForDeletionBatch, localTransactions],
  );

  // Initialize data grid
  const dataGrid = useDataGrid<LocalTransaction>({
    data: localTransactions,
    columns,
    getRowId: (row) => row.id,
    enableRowSelection: true,
    enableMultiRowSelection: true,
    enableSorting: true,
    enableColumnFilters: true,
    enableSearch: true,
    enablePaste: true,
    manualSorting: true, // Server-side sorting - prevents row reordering during edits
    onDataChange,
    onRowAdd,
    onRowsAdd,
    onRowsDelete,
    onSortingChange,
    onColumnVisibilityChange: setColumnVisibility,
    onColumnOrderChange: columnLayout.setColumnOrder,
    onColumnPinningChange: columnLayout.setColumnPinning,
    state: {
      columnVisibility,
      columnOrder: columnLayout.columnOrder,
      columnPinning: columnLayout.columnPinning,
    },
    initialState: { sorting },
  });

  const selectedRows = dataGrid.table.getSelectedRowModel().rows;
  const selectedRowCount = selectedRows.length;

  // Count selected rows that are pending review (needsReview=true and not new)
  const selectedPendingCount = useMemo(
    () => selectedRows.filter((row) => isPendingReview(row.original)).length,
    [selectedRows],
  );

  // Link state: validate that the 2-row selection is a valid TRANSFER_IN/TRANSFER_OUT pair
  const [transferDialogOpen, setTransferDialogOpen] = useState(false);
  const [transferDialogMode, setTransferDialogMode] = useState<"link" | "unlink">("link");

  const linkValidation = useMemo(() => {
    if (selectedRows.length !== 2) {
      return { canLink: false, reason: "" } as const;
    }
    const [first, second] = selectedRows.map((row) => row.original);
    if (first.isNew || second.isNew) {
      return {
        canLink: false,
        reason: t("activity:datagrid.link_reason_save_new"),
      } as const;
    }
    if (dirtyTransactionIds.has(first.id) || dirtyTransactionIds.has(second.id)) {
      return {
        canLink: false,
        reason: t("activity:datagrid.link_reason_save_pending"),
      } as const;
    }
    const types = new Set([first.activityType, second.activityType]);
    if (
      !types.has(ActivityType.TRANSFER_IN) ||
      !types.has(ActivityType.TRANSFER_OUT) ||
      types.size !== 2
    ) {
      return {
        canLink: false,
        reason: t("activity:datagrid.link_reason_select_pair"),
      } as const;
    }
    if (first.sourceGroupId || second.sourceGroupId) {
      return {
        canLink: false,
        reason: t("activity:datagrid.link_reason_already_linked"),
      } as const;
    }
    const transferIn = first.activityType === ActivityType.TRANSFER_IN ? first : second;
    const transferOut = first.activityType === ActivityType.TRANSFER_OUT ? first : second;
    if (
      transferIn.accountId === transferOut.accountId &&
      !isSameAccountCashFxConversion(transferIn, transferOut)
    ) {
      return {
        canLink: false,
        reason: t("activity:datagrid.link_reason_same_account_fx"),
      } as const;
    }
    return { canLink: true, transferIn, transferOut } as const;
  }, [selectedRows, dirtyTransactionIds, t]);

  const unlinkValidation = useMemo(() => {
    if (selectedRows.length !== 2) {
      return { canUnlink: false, reason: "" } as const;
    }
    const [first, second] = selectedRows.map((row) => row.original);
    if (first.isNew || second.isNew) {
      return {
        canUnlink: false,
        reason: t("activity:datagrid.unlink_reason_save_new"),
      } as const;
    }
    if (dirtyTransactionIds.has(first.id) || dirtyTransactionIds.has(second.id)) {
      return {
        canUnlink: false,
        reason: t("activity:datagrid.unlink_reason_save_pending"),
      } as const;
    }
    const types = new Set([first.activityType, second.activityType]);
    if (
      !types.has(ActivityType.TRANSFER_IN) ||
      !types.has(ActivityType.TRANSFER_OUT) ||
      types.size !== 2
    ) {
      return {
        canUnlink: false,
        reason: t("activity:datagrid.link_reason_select_pair"),
      } as const;
    }
    if (!first.sourceGroupId || !second.sourceGroupId) {
      return {
        canUnlink: false,
        reason: t("activity:datagrid.unlink_reason_must_be_linked"),
      } as const;
    }
    if (first.sourceGroupId !== second.sourceGroupId) {
      return {
        canUnlink: false,
        reason: t("activity:datagrid.unlink_reason_different_transfers"),
      } as const;
    }
    const transferIn = first.activityType === ActivityType.TRANSFER_IN ? first : second;
    const transferOut = first.activityType === ActivityType.TRANSFER_OUT ? first : second;
    return { canUnlink: true, transferIn, transferOut } as const;
  }, [selectedRows, dirtyTransactionIds, t]);

  // Two rows of a conversion share a group too, but are no transfer to unlink.
  const showUnlinkSelected = useMemo(
    () =>
      selectedRows.length === 2 &&
      selectedRows.every(
        (row) => !!row.original.sourceGroupId && !isConversionActivity(row.original),
      ),
    [selectedRows],
  );

  const linkWarnings = useMemo(() => {
    if (!linkValidation.canLink) return [] as string[];
    const { transferIn, transferOut } = linkValidation;
    const warnings: string[] = [];
    const sameAccountFx = isSameAccountCashFxConversion(transferIn, transferOut);
    if (sameAccountFx) {
      const inDate = new Date(transferIn.date).getTime();
      const outDate = new Date(transferOut.date).getTime();
      if (Number.isFinite(inDate) && Number.isFinite(outDate)) {
        const dayDiff = Math.abs(inDate - outDate) / (1000 * 60 * 60 * 24);
        if (dayDiff > 7) {
          warnings.push(t("activity:datagrid.warn_dates_differ", { count: Math.round(dayDiff) }));
        }
      }
      return warnings;
    }
    if (transferIn.currency !== transferOut.currency) {
      warnings.push(
        t("activity:datagrid.warn_currencies_differ", {
          from: transferOut.currency,
          to: transferIn.currency,
        }),
      );
    }
    const inAmount = Number(
      transferIn.amount ?? (nonCashTransferAssetKey(transferIn) ? transferIn.unitPrice : 0),
    );
    const outAmount = Number(
      transferOut.amount ?? (nonCashTransferAssetKey(transferOut) ? transferOut.unitPrice : 0),
    );
    if (Number.isFinite(inAmount) && Number.isFinite(outAmount) && inAmount && outAmount) {
      const diff = Math.abs(inAmount - outAmount) / Math.max(inAmount, outAmount);
      if (diff > 0.01) {
        warnings.push(t("activity:datagrid.warn_amounts_differ"));
      }
    }
    const inDate = new Date(transferIn.date).getTime();
    const outDate = new Date(transferOut.date).getTime();
    if (Number.isFinite(inDate) && Number.isFinite(outDate)) {
      const dayDiff = Math.abs(inDate - outDate) / (1000 * 60 * 60 * 24);
      if (dayDiff > 7) {
        warnings.push(t("activity:datagrid.warn_dates_differ", { count: Math.round(dayDiff) }));
      }
    }
    return warnings;
  }, [linkValidation, t]);

  const handleLinkConfirm = useCallback(async () => {
    if (!linkValidation.canLink) return;
    await linkTransferActivitiesMutation.mutateAsync({
      activityAId: linkValidation.transferIn.id,
      activityBId: linkValidation.transferOut.id,
    });
    setTransferDialogOpen(false);
    dataGrid.table.resetRowSelection();
    onRefetch();
  }, [linkValidation, linkTransferActivitiesMutation, dataGrid.table, onRefetch]);

  const handleUnlinkConfirm = useCallback(async () => {
    if (!unlinkValidation.canUnlink) return;
    await unlinkTransferActivitiesMutation.mutateAsync({
      activityAId: unlinkValidation.transferIn.id,
      activityBId: unlinkValidation.transferOut.id,
    });
    setTransferDialogOpen(false);
    dataGrid.table.resetRowSelection();
    onRefetch();
  }, [unlinkValidation, unlinkTransferActivitiesMutation, dataGrid.table, onRefetch]);

  // Delete selected rows handler
  const deleteSelectedRows = useCallback(() => {
    const selected = dataGrid.table.getSelectedRowModel().rows;
    if (selected.length === 0) return;

    const selectedTransactions = selected.map((row) => row.original);
    onRowsDelete(selectedTransactions);
    dataGrid.table.resetRowSelection();
  }, [dataGrid.table, onRowsDelete]);

  // Approve selected synced activities (mark needsReview=false)
  const approveSelectedRows = useCallback(() => {
    const selected = dataGrid.table.getSelectedRowModel().rows;
    const pendingToApprove = selected
      .filter((row) => isPendingReview(row.original))
      .map((row) => row.original);

    if (pendingToApprove.length === 0) return;

    const { approvable, incomplete, relinkDuplicates } =
      partitionReviewRowsForApproval(pendingToApprove);
    const approvableIds = new Set(approvable.map((transaction) => transaction.id));

    // Draft review rows require an explicit lifecycle transition. Posted and
    // Pending rows keep their existing lifecycle.
    if (approvable.length > 0) {
      setLocalTransactions((prev) =>
        prev.map((transaction) => {
          if (approvableIds.has(transaction.id)) {
            return {
              ...transaction,
              needsReview: false,
              status:
                transaction.status === ActivityStatus.DRAFT
                  ? ActivityStatus.POSTED
                  : transaction.status,
            };
          }
          return transaction;
        }),
      );

      // Mark only complete approvals as dirty so unresolved rows remain in review.
      markDirtyBatch(approvable.map((transaction) => transaction.id));
    }
    dataGrid.table.resetRowSelection();

    if (incomplete.length > 0) {
      toast({
        title: t("activity:datagrid.approve_missing_amount", { count: incomplete.length }),
        description: t("activity:datagrid.approve_missing_amount_description"),
        variant: "destructive",
      });
    }
    if (relinkDuplicates.length > 0) {
      toast({
        title: t("connect:relink.duplicate.bulkApproveSkippedTitle", {
          count: relinkDuplicates.length,
        }),
        description: t("connect:relink.duplicate.bulkApproveSkippedDescription"),
      });
    }
  }, [dataGrid.table, markDirtyBatch, setLocalTransactions, t]);

  // Save activities hook with validation and error handling
  const { saveActivities, isSaving } = useSaveActivities({
    localTransactions,
    dirtyTransactionIds,
    pendingDeleteIds,
    resolveTransactionCurrency,
    dirtyCurrencyLookup,
    assetCurrencyLookup,
    fallbackCurrency,
    setLocalTransactions,
    resetChangeState,
    resetRowSelection: () => dataGrid.table.resetRowSelection(),
    onRefetch,
  });

  // Save changes handler
  const handleSaveChanges = useCallback(async () => {
    if (!hasUnsavedChanges) return;
    await saveActivities();
  }, [hasUnsavedChanges, saveActivities]);

  // Cancel changes handler
  const handleCancelChanges = useCallback(() => {
    resetChangeState();
    dataGrid.table.resetRowSelection();
    setLocalTransactions((prev) => prev.filter((transaction) => !transaction.isNew));
    onRefetch();
    toast({
      title: t("activity:datagrid_changes_discarded"),
      description: t("activity:datagrid_unsaved_cleared"),
      variant: "default",
    });
  }, [dataGrid.table, onRefetch, resetChangeState, setLocalTransactions, t]);

  // Get default currency for custom asset dialog from the row's account
  const dialogDefaultCurrency =
    customAssetDialog.rowIndex >= 0 && localTransactions[customAssetDialog.rowIndex]
      ? (localTransactions[customAssetDialog.rowIndex].accountCurrency ?? fallbackCurrency)
      : fallbackCurrency;
  let dialogActivityIn: LocalTransaction | undefined;
  let dialogActivityOut: LocalTransaction | undefined;
  if (transferDialogMode === "link" && linkValidation.canLink) {
    dialogActivityIn = linkValidation.transferIn;
    dialogActivityOut = linkValidation.transferOut;
  } else if (transferDialogMode === "unlink" && unlinkValidation.canUnlink) {
    dialogActivityIn = unlinkValidation.transferIn;
    dialogActivityOut = unlinkValidation.transferOut;
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col space-y-3">
      <ActivityDataGridToolbar
        selectedRowCount={selectedRowCount}
        selectedPendingCount={selectedPendingCount}
        hasUnsavedChanges={hasUnsavedChanges}
        changesSummary={changesSummary}
        isSaving={isSaving}
        table={dataGrid.table}
        hasCustomColumnOrder={columnLayout.hasCustomColumnOrder}
        onAddRow={() => dataGrid.onRowAdd?.()}
        onDeleteSelected={deleteSelectedRows}
        onApproveSelected={approveSelectedRows}
        onSave={handleSaveChanges}
        onCancel={handleCancelChanges}
        onLinkSelected={() => {
          setTransferDialogMode("link");
          setTransferDialogOpen(true);
        }}
        canLinkSelected={linkValidation.canLink}
        linkDisabledReason={linkValidation.canLink ? undefined : linkValidation.reason}
        isLinking={linkTransferActivitiesMutation.isPending}
        onUnlinkSelected={() => {
          setTransferDialogMode("unlink");
          setTransferDialogOpen(true);
        }}
        showUnlinkSelected={showUnlinkSelected}
        canUnlinkSelected={unlinkValidation.canUnlink}
        unlinkDisabledReason={unlinkValidation.canUnlink ? undefined : unlinkValidation.reason}
        isUnlinking={unlinkTransferActivitiesMutation.isPending}
      />

      <div className="min-h-0 flex-1">
        <DataGrid {...dataGrid} stretchColumns height="calc(100vh - 260px)" />
      </div>

      <ActivityDataGridPagination
        pageIndex={pageIndex}
        pageSize={pageSize}
        pageCount={pageCount}
        totalRowCount={totalRowCount}
        isFetching={isFetching}
        onPageChange={onPageChange}
        onPageSizeChange={onPageSizeChange}
      />

      <CreateCustomAssetDialog
        open={customAssetDialog.open}
        onOpenChange={(open) => {
          if (!open) {
            setCustomAssetDialog({ open: false, rowIndex: -1, symbol: "" });
          }
        }}
        onAssetCreated={handleCustomAssetCreated}
        defaultSymbol={customAssetDialog.symbol}
        defaultCurrency={dialogDefaultCurrency}
      />

      <LinkTransferModal
        isOpen={transferDialogOpen}
        mode={transferDialogMode}
        isProcessing={
          transferDialogMode === "link"
            ? linkTransferActivitiesMutation.isPending
            : unlinkTransferActivitiesMutation.isPending
        }
        activityIn={dialogActivityIn}
        activityOut={dialogActivityOut}
        warnings={transferDialogMode === "link" ? linkWarnings : []}
        onConfirm={transferDialogMode === "link" ? handleLinkConfirm : handleUnlinkConfirm}
        onCancel={() => setTransferDialogOpen(false)}
      />

      <TransferMatchDialog
        open={rowTransferDialog.open}
        mode={rowTransferDialog.mode}
        sourceActivity={rowTransferDialog.activity}
        accounts={transferMatchAccounts ?? accounts}
        onOpenChange={(open) =>
          setRowTransferDialog((prev) => ({
            ...prev,
            open,
            activity: open ? prev.activity : null,
          }))
        }
        onComplete={() => {
          dataGrid.table.resetRowSelection();
          return onRefetch();
        }}
      />

      <ActivityDeleteModal
        isOpen={!!pendingDeleteActivity}
        linkedTransfer={true}
        conversion={isConversionActivity(pendingDeleteActivity ?? undefined)}
        onConfirm={() => {
          if (pendingDeleteActivity) {
            executePairedDelete(pendingDeleteActivity);
            setPendingDeleteActivity(null);
          }
        }}
        onCancel={() => setPendingDeleteActivity(null)}
      />
    </div>
  );
}
