import { searchTicker } from "@/adapters";
import {
  isAssetBackedIncomeSubtype,
  isAssetIdentityRequired,
  isCashActivity,
  localizeActivitySubtypeName,
  localizeActivityTypeName,
  supportsPerformanceBoundary,
} from "@/lib/activity-utils";
import {
  ActivityStatus,
  ActivityType,
  getExchangeDisplayName,
  INSTRUMENT_TYPE_OPTIONS,
  SUBTYPES_BY_ACTIVITY_TYPE,
} from "@/lib/constants";
import { formatOptionSubtitle, parseOccSymbol } from "@/lib/occ-symbol";
import type { Account, ActivityDetails } from "@/lib/types";
import type { ColumnDef } from "@tanstack/react-table";
import {
  Badge,
  Checkbox,
  type FormattingApi,
  type SymbolSearchResult,
  useAmountFormatting,
  useDateFormatting,
} from "@wealthfolio/ui";
import type { TFunction } from "i18next";
import { useCallback, useMemo } from "react";
import { useTranslation } from "react-i18next";
import { ActivityOperations } from "../activity-operations";
import { ActivityTypeBadge } from "../activity-type-badge";
import { StatusHeaderIndicator, StatusIndicator } from "./status-indicator";
import { isPendingReview, type LocalTransaction } from "./types";
import { NeedsReviewStripe } from "@/components/needs-review";
import { SELECTION_SLOT } from "@/lib/hover-slot";

// Status badge variants (labels are resolved via translation at render time)
const STATUS_VARIANT: Record<string, "default" | "secondary" | "outline" | "destructive"> = {
  [ActivityStatus.POSTED]: "default",
  [ActivityStatus.PENDING]: "secondary",
  [ActivityStatus.DRAFT]: "outline",
  [ActivityStatus.VOID]: "destructive",
};

const STATUS_LABEL_KEY: Record<string, string> = {
  [ActivityStatus.POSTED]: "activity:detail.status_posted",
  [ActivityStatus.PENDING]: "activity:detail.status_pending",
  [ActivityStatus.DRAFT]: "activity:detail.status_draft",
  [ActivityStatus.VOID]: "activity:detail.status_void",
};

const isTransferActivity = (activityType: string | undefined): boolean => {
  return activityType === ActivityType.TRANSFER_IN || activityType === ActivityType.TRANSFER_OUT;
};

const normalizeActivityToken = (value: string | null | undefined): string =>
  value?.trim().toUpperCase() ?? "";

const shouldDisplaySubtype = (
  transaction: LocalTransaction | undefined,
  activityType: string | undefined,
  subtype: string | null | undefined,
): boolean => {
  const normalizedSubtype = normalizeActivityToken(subtype);
  if (!normalizedSubtype) return false;

  const normalizedActivityType = normalizeActivityToken(activityType);
  return (
    normalizedSubtype !== normalizedActivityType || (!!transaction && isPendingReview(transaction))
  );
};

export const shouldDisplaySubtypeInTypeColumn = (
  showSubtypeInType: boolean,
  transaction: LocalTransaction | undefined,
  activityType: string | undefined,
  subtype: string | null | undefined,
): boolean => showSubtypeInType && shouldDisplaySubtype(transaction, activityType, subtype);

/** The symbol cell's second line: an option's contract, or the exchange. */
export const getSymbolDisplayContext = (
  row: LocalTransaction,
  formatting: Pick<FormattingApi, "formatCalendarDate" | "formatPrice">,
): string | undefined => {
  const symbol = normalizeActivityToken(row.assetSymbol);
  if (!symbol || symbol === "CASH" || symbol.startsWith("$CASH")) {
    return undefined;
  }
  // Show contract description for options
  const parsed = row.instrumentType === "OPTION" ? parseOccSymbol(symbol) : null;
  if (parsed) {
    // The loaded quote currency is the saved asset's. A changed symbol uses the
    // picked symbol's, which saving sends for the asset.
    const symbolChanged = symbol !== normalizeActivityToken(row._originalAssetSymbol);
    const quoteCcy = symbolChanged ? row.pendingQuoteCcy : row.assetQuoteCcy;
    return formatOptionSubtitle(parsed, quoteCcy ?? row.currency, formatting);
  }
  return getExchangeDisplayName(row.exchangeMic);
};

const getSubtypeDisplayLabel = (t: TFunction, subtype: string, optionLabel?: string): string => {
  return optionLabel ?? localizeActivitySubtypeName(t, subtype);
};

/**
 * The row gutter: for a row pending review, the review icon (and the stripe on
 * the leading edge), then the selection checkbox. The icon comes first so it
 * lines up with the stripe and never moves when the checkbox appears on hover.
 */
export function createSelectColumn<TRow extends LocalTransaction>(t: TFunction): ColumnDef<TRow> {
  return {
    id: "select",
    header: ({ table }) => {
      const hasRowsToReview = table.getRowModel().rows.some((row) => isPendingReview(row.original));
      return (
        <div className="flex items-center gap-1.5">
          {/* The icon's slot is kept on every row, so the checkboxes line up. */}
          <span className="flex w-3.5 shrink-0">
            <StatusHeaderIndicator hasRowsToReview={hasRowsToReview} />
          </span>
          <Checkbox
            checked={table.getIsAllRowsSelected()}
            indeterminate={table.getIsSomeRowsSelected()}
            onCheckedChange={(checked) => table.toggleAllRowsSelected(Boolean(checked))}
            aria-label={t("activity:datagrid.select_all_rows")}
          />
        </div>
      );
    },
    cell: ({ row }) => (
      <div className="flex items-center gap-1.5">
        {isPendingReview(row.original) && <NeedsReviewStripe />}
        <span className="flex w-3.5 shrink-0">
          <StatusIndicator transaction={row.original} />
        </span>
        <Checkbox
          checked={row.getIsSelected()}
          onCheckedChange={(checked) => row.toggleSelected(Boolean(checked))}
          aria-label={t("activity:datagrid.select_row")}
          // Shown on hover or focus until a row is selected, as in the activity table.
          className={SELECTION_SLOT}
        />
      </div>
    ),
    // px-3 either side, the 14px icon slot, the gap and the 16px checkbox.
    size: 60,
    minSize: 60,
    maxSize: 60,
    enableSorting: false,
    enableResizing: false,
    enableHiding: false,
    enablePinning: false,
  };
}

interface UseActivityColumnsOptions {
  accounts: Account[];
  onEditActivity: (activity: ActivityDetails) => void;
  onDuplicate: (activity: ActivityDetails) => void;
  onDelete: (activity: ActivityDetails) => void;
  onLinkTransfer?: (activity: ActivityDetails) => void;
  onUnlinkTransfer?: (activity: ActivityDetails) => void;
  showSubtypeInType: boolean;
  /** Called when a symbol is selected from search, with the full result including exchangeMic */
  onSymbolSelect?: (rowIndex: number, result: SymbolSearchResult) => void;
  /** Called when user wants to create a custom asset. Opens a dialog to collect asset metadata. */
  onCreateCustomAsset?: (rowIndex: number, symbol: string) => void;
}

/**
 * Hook to create column definitions for the activity data grid
 */
export function useActivityColumns({
  accounts,
  onEditActivity,
  onDuplicate,
  onDelete,
  onLinkTransfer,
  onUnlinkTransfer,
  showSubtypeInType,
  onSymbolSelect,
  onCreateCustomAsset,
}: UseActivityColumnsOptions) {
  const amountFormatting = useAmountFormatting();
  const dateFormatting = useDateFormatting();

  const formatting = { ...dateFormatting, ...amountFormatting };

  const { t } = useTranslation();

  const activityTypeOptions = useMemo(
    () =>
      (Object.values(ActivityType) as ActivityType[]).map((type) => ({
        value: type,
        label: localizeActivityTypeName(t, type),
      })),
    [t],
  );

  const accountTypeById = useMemo(
    () => new Map(accounts.map((account) => [account.id, account.accountType])),
    [accounts],
  );
  const accountOptions = useMemo(
    () =>
      accounts.map((account) => ({
        value: account.id,
        label: account.name,
      })),
    [accounts],
  );

  const handleSymbolSearch = useCallback(async (query: string): Promise<SymbolSearchResult[]> => {
    return searchTicker(query);
  }, []);

  const columns = useMemo<ColumnDef<LocalTransaction>[]>(
    () => [
      // === Pinned left (always visible) ===
      // 1. Row gutter: review icon and selection checkbox.
      createSelectColumn<LocalTransaction>(t),
      // 3. Date & Time (primary sort key)
      {
        id: "date",
        accessorKey: "date",
        header: t("activity:datagrid.column.date_time"),
        size: 180,
        meta: { cell: { variant: "datetime" } },
      },
      // 4. Account
      {
        id: "accountName",
        accessorKey: "accountId",
        header: t("activity:datagrid.column.account"),
        size: 180,
        meta: { cell: { variant: "select", options: accountOptions } },
      },

      // === Identity / classification ===
      // 5. Type
      {
        accessorKey: "activityType",
        header: t("activity:datagrid.column.type"),
        size: 150,
        enablePinning: false,
        meta: {
          renderKey: showSubtypeInType,
          getRenderKey: (rowData) => {
            if (!showSubtypeInType) return null;
            const transaction = rowData as LocalTransaction;
            return JSON.stringify([
              transaction.subtype ?? null,
              transaction.needsReview,
              transaction.isNew === true,
            ]);
          },
          cell: {
            variant: "select",
            options: activityTypeOptions,
            valueRenderer: (value: string, _option, rowData) => {
              const transaction = rowData as LocalTransaction | undefined;
              const subtype = transaction?.subtype;

              return (
                <ActivityTypeBadge
                  type={value as ActivityType}
                  subtype={
                    shouldDisplaySubtypeInTypeColumn(showSubtypeInType, transaction, value, subtype)
                      ? subtype
                      : undefined
                  }
                  className="text-xs font-normal"
                />
              );
            },
          },
        },
      },
      // 6. Subtype (hidden by default; dynamic options based on activity type)
      {
        id: "subtype",
        accessorKey: "subtype",
        header: t("activity:datagrid.column.subtype"),
        size: 160,
        enableSorting: false,
        enableHiding: true,
        meta: {
          cell: {
            variant: "select",
            // Dynamic options based on activity type
            // oxlint-disable-next-line typescript/no-explicit-any
            options: ((rowData: any) => {
              const activityType = rowData?.activityType?.toUpperCase();
              if (!activityType) return [];
              const allowedSubtypes = SUBTYPES_BY_ACTIVITY_TYPE[activityType] || [];
              return allowedSubtypes.map((subtype) => ({
                value: subtype,
                label: localizeActivitySubtypeName(t, subtype),
              }));
            }) as any,
            allowEmpty: true,
            emptyLabel: t("activity:form.subtype_none"),
            valueRenderer: (value: string, option, rowData) => {
              const transaction = rowData as LocalTransaction | undefined;
              if (!shouldDisplaySubtype(transaction, transaction?.activityType, value)) {
                return null;
              }

              const displayLabel = getSubtypeDisplayLabel(t, value, option?.label);

              return (
                <Badge
                  variant="secondary"
                  className="max-w-full min-w-0 rounded-sm px-1.5 text-xs"
                  title={displayLabel}
                >
                  <span className="min-w-0 truncate">{displayLabel}</span>
                </Badge>
              );
            },
          },
        },
      },
      // 7. Explicit performance boundary for transfers and credits
      {
        id: "isExternal",
        accessorKey: "isExternal",
        header: t("activity:datagrid.column.external"),
        size: 80,
        enableSorting: false,
        enableHiding: true,
        meta: {
          cell: {
            variant: "checkbox",
            isDisabled: (rowData: unknown) => {
              const row = rowData as LocalTransaction;
              return !supportsPerformanceBoundary(row.activityType);
            },
          },
        },
      },
      // 8. Symbol
      {
        accessorKey: "assetSymbol",
        header: t("activity:datagrid.column.symbol"),
        size: 160,
        meta: {
          // The display context reads more than the symbol, such as the quote currency.
          getRenderKey: (rowData) => getSymbolDisplayContext(rowData, formatting),
          cell: {
            variant: "symbol",
            isDisabled: (rowData: unknown) => {
              const row = rowData as LocalTransaction;
              return (
                isCashActivity(row.activityType ?? "") &&
                !isAssetBackedIncomeSubtype(row.activityType ?? "", row.subtype) &&
                !isTransferActivity(row.activityType)
              );
            },
            getDisplayContext: (rowData: unknown) =>
              getSymbolDisplayContext(rowData as LocalTransaction, formatting),
            isClearable: (rowData: unknown) => {
              const row = rowData as LocalTransaction;
              return !isAssetIdentityRequired(row.activityType ?? "", row.subtype);
            },
            onSearch: handleSymbolSearch,
            onSelect: onSymbolSelect
              ? (rowIndex: number, _symbol: string, result?: SymbolSearchResult) => {
                  if (result) {
                    onSymbolSelect(rowIndex, result);
                  }
                }
              : undefined,
            onCreateCustomAsset,
          },
        },
      },

      // 9. Instrument Type (hidden by default, editable select)
      {
        id: "instrumentType",
        accessorKey: "instrumentType",
        header: t("activity:datagrid.column.instrument"),
        size: 120,
        enableSorting: false,
        enableHiding: true,
        meta: {
          cell: {
            variant: "select",
            options: INSTRUMENT_TYPE_OPTIONS.map((opt) => ({
              value: opt.value,
              label: t(`asset:createSecurity.instrumentType.${opt.value.toLowerCase()}`),
            })),
            allowEmpty: true,
            emptyLabel: t("activity:datagrid.instrument_auto"),
          },
        },
      },

      // === Numbers (grouped, right-aligned) ===
      // 10. Quantity
      {
        accessorKey: "quantity",
        header: t("activity:datagrid.column.quantity"),
        size: 120,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 9. Price
      {
        accessorKey: "unitPrice",
        header: t("activity:datagrid.column.price"),
        size: 120,
        enableSorting: false,
        meta: {
          helpText: t("activity:datagrid.unit_price_help"),
          cell: { variant: "number", step: 0.000001, valueType: "string" },
        },
      },
      // 10. Amount (most important money column)
      {
        accessorKey: "amount",
        header: t("activity:datagrid.column.amount"),
        size: 120,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 11. Currency
      {
        accessorKey: "currency",
        header: t("activity:datagrid.column.currency"),
        size: 110,
        enableSorting: false,
        meta: { cell: { variant: "currency" } },
      },
      // 12. Fee
      {
        accessorKey: "fee",
        header: t("activity:datagrid.column.fee"),
        size: 100,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 13. Tax
      {
        accessorKey: "tax",
        header: t("activity:datagrid.column.tax"),
        size: 100,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 14. FX Rate (lowest priority; often hidden)
      {
        accessorKey: "fxRate",
        header: t("activity:datagrid.column.fx_rate"),
        size: 100,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },

      // === Notes + actions ===
      // 14. The statement's text
      {
        accessorKey: "description",
        header: t("activity:datagrid.column.description"),
        size: 220,
        enableSorting: false,
        meta: { cell: { variant: "long-text" } },
      },
      // 15. Comment
      {
        accessorKey: "comment",
        header: t("activity:datagrid.column.comment"),
        size: 260,
        enableSorting: false,
        meta: { cell: { variant: "long-text" } },
      },
      // 15. Activity Status (badge)
      {
        id: "activityStatus",
        accessorKey: "status",
        header: t("activity:datagrid.column.status"),
        size: 100,
        enableSorting: false,
        enableHiding: true,
        cell: ({ row }) => {
          const status = row.original.status;
          if (!status) return <span className="text-muted-foreground">—</span>;
          const variant = STATUS_VARIANT[status] ?? "default";
          const labelKey = STATUS_LABEL_KEY[status];
          const label = labelKey ? t(labelKey) : status;
          return (
            <Badge variant={variant} className="text-xs font-normal">
              {label}
            </Badge>
          );
        },
      },
      // 16. Actions
      {
        id: "actions",
        header: () => null,
        size: 64,
        enableSorting: false,
        enableResizing: false,
        enableHiding: false,
        cell: ({ row }) => (
          <div className="flex size-full items-center justify-center">
            <ActivityOperations
              activity={row.original}
              onEdit={onEditActivity}
              onDuplicate={onDuplicate}
              onDelete={onDelete}
              onLinkTransfer={onLinkTransfer}
              onUnlinkTransfer={onUnlinkTransfer}
              accountType={accountTypeById.get(row.original.accountId)}
            />
          </div>
        ),
      },
    ],
    [
      accountOptions,
      accountTypeById,
      activityTypeOptions,
      formatting,
      handleSymbolSearch,
      onCreateCustomAsset,
      onDelete,
      onDuplicate,
      onEditActivity,
      onLinkTransfer,
      onUnlinkTransfer,
      onSymbolSelect,
      showSubtypeInType,
      t,
    ],
  );

  return columns;
}
