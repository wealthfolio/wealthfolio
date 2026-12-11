import { useCallback, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { ColumnDef } from "@tanstack/react-table";
import { isValid, parseISO } from "date-fns";
import {
  AmountDisplay,
  Button,
  DataGrid,
  FormRowGroup,
  Icons,
  useAmountFormatting,
  useDataGrid,
  useDateFormatting,
  useNumberFormatting,
  type SymbolSearchResult,
} from "@wealthfolio/ui";
import { searchTicker } from "@/adapters";
import { CreateCustomAssetDialog } from "@/components/create-custom-asset-dialog";
import { useAccounts } from "@/hooks/use-accounts";
import { useSettingsContext } from "@/lib/settings-provider";
import { ReviewRowCard, VirtualReviewCards } from "./import-review-list";
import { parseDraftNumber } from "./import-review-list-utils";
import { EditorCurrencyRow, EditorNumberRow, ReviewEditorSheet } from "./import-review-row-editor";

// ─────────────────────────────────────────────────────────────────────────────
// Types
// ─────────────────────────────────────────────────────────────────────────────

export interface HoldingsRow {
  /** Index into the original parsedRows array */
  rowIndex: number;
  /** Parsed date (YYYY-MM-DD) or raw string if unparseable */
  date: string;
  /** Raw symbol from CSV (before mapping) */
  rawSymbol: string;
  /** Resolved symbol (after mapping) — this is what the grid displays/edits */
  symbol: string;
  /** Whether this is a $CASH row */
  isCash: boolean;
  quantity: string;
  avgCost: string;
  currency: string;
  providerId?: string;
  providerSymbol?: string;
}

export interface HoldingsDataGridProps {
  rows: HoldingsRow[];
  onDataChange: (nextRows: HoldingsRow[]) => void;
  onSymbolSelect?: (rowIndex: number, symbol: string, result?: SymbolSearchResult) => void;
  enableSymbolEditing?: boolean;
}

// ─────────────────────────────────────────────────────────────────────────────
// Column Definitions
// ─────────────────────────────────────────────────────────────────────────────

interface UseHoldingsColumnsOptions {
  onSymbolSearch: (query: string) => Promise<SymbolSearchResult[]>;
  onSymbolSelect?: (rowIndex: number, symbol: string, result?: SymbolSearchResult) => void;
  onCreateCustomAsset?: (rowIndex: number, symbol: string) => void;
  enableSymbolEditing: boolean;
}

function useHoldingsColumns({
  onSymbolSearch,
  onSymbolSelect,
  onCreateCustomAsset,
  enableSymbolEditing,
}: UseHoldingsColumnsOptions): ColumnDef<HoldingsRow>[] {
  const { t } = useTranslation();
  return useMemo<ColumnDef<HoldingsRow>[]>(
    () => [
      // 1. Row number
      {
        id: "status",
        header: () => "#",
        cell: ({ row }) => (
          <span className="text-muted-foreground text-xs">{row.original.rowIndex + 1}</span>
        ),
        size: 50,
        minSize: 50,
        maxSize: 50,
        enableSorting: false,
        enableResizing: false,
        enableHiding: false,
        enablePinning: false,
      },
      // 2. Date (read-only)
      {
        id: "date",
        accessorKey: "date",
        header: t("activity:import.columns.date"),
        size: 120,
        meta: { cell: { variant: "short-text" } },
      },
      // 3. Symbol (with search)
      {
        id: "symbol",
        accessorKey: "symbol",
        header: t("activity:import.columns.symbol"),
        size: 160,
        meta: enableSymbolEditing
          ? {
              cell: {
                variant: "symbol",
                onSearch: onSymbolSearch,
                onSelect: onSymbolSelect,
                onCreateCustomAsset,
                isDisabled: (rowData: unknown) => (rowData as HoldingsRow).isCash,
              },
            }
          : { cell: { variant: "short-text" } },
      },
      // 4. Quantity
      {
        id: "quantity",
        accessorKey: "quantity",
        header: t("activity:import.columns.quantity"),
        size: 120,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 5. Avg Cost
      {
        id: "avgCost",
        accessorKey: "avgCost",
        header: t("activity:import.columns.avgCost"),
        size: 120,
        enableSorting: false,
        meta: { cell: { variant: "number", step: 0.000001, valueType: "string" } },
      },
      // 6. Currency
      {
        id: "currency",
        accessorKey: "currency",
        header: t("activity:import.columns.currency"),
        size: 110,
        enableSorting: false,
        meta: { cell: { variant: "currency" } },
      },
    ],
    [enableSymbolEditing, onSymbolSearch, onSymbolSelect, onCreateCustomAsset, t],
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Component
// ─────────────────────────────────────────────────────────────────────────────

export function HoldingsDataGrid({
  rows,
  onDataChange,
  onSymbolSelect,
  enableSymbolEditing = true,
}: HoldingsDataGridProps) {
  const { settings } = useSettingsContext();
  const fallbackCurrency = settings?.baseCurrency ?? "USD";

  // Custom asset dialog state
  const [customAssetDialog, setCustomAssetDialog] = useState<{
    open: boolean;
    rowIndex: number;
    symbol: string;
  }>({ open: false, rowIndex: -1, symbol: "" });

  // Symbol search handler
  const handleSymbolSearch = useCallback(async (query: string): Promise<SymbolSearchResult[]> => {
    return searchTicker(query);
  }, []);

  // Symbol selection handler
  const handleSymbolSelect = useCallback(
    (rowIndex: number, _symbol: string, result?: SymbolSearchResult) => {
      if (!result) return;
      const row = rows[rowIndex];
      if (!row) return;

      const currency = result.currency ?? row.currency ?? fallbackCurrency;
      const canonicalSymbol = (result.canonicalSymbol || result.symbol).trim().toUpperCase();
      onSymbolSelect?.(row.rowIndex, canonicalSymbol, result);

      // Also update currency from search result
      const nextRows = [...rows];
      nextRows[rowIndex] = {
        ...nextRows[rowIndex],
        symbol: canonicalSymbol,
        currency,
        providerId: result.providerId,
        providerSymbol: result.providerSymbol,
      };
      onDataChange(nextRows);
    },
    [rows, fallbackCurrency, onSymbolSelect, onDataChange],
  );

  // Create custom asset
  const handleCreateCustomAsset = useCallback((rowIndex: number, symbol: string) => {
    setCustomAssetDialog({ open: true, rowIndex, symbol });
  }, []);

  const handleCustomAssetCreated = useCallback(
    (result: SymbolSearchResult) => {
      const { rowIndex } = customAssetDialog;
      if (rowIndex < 0) return;
      const row = rows[rowIndex];
      if (!row) return;

      const currency = result.currency ?? row.currency ?? fallbackCurrency;
      const canonicalSymbol = (result.canonicalSymbol || result.symbol).trim().toUpperCase();
      onSymbolSelect?.(row.rowIndex, canonicalSymbol, result);

      const nextRows = [...rows];
      nextRows[rowIndex] = {
        ...nextRows[rowIndex],
        symbol: canonicalSymbol,
        currency,
        providerId: result.providerId,
        providerSymbol: result.providerSymbol,
      };
      onDataChange(nextRows);

      setCustomAssetDialog({ open: false, rowIndex: -1, symbol: "" });
    },
    [customAssetDialog, rows, fallbackCurrency, onSymbolSelect, onDataChange],
  );

  // Column definitions
  const columns = useHoldingsColumns({
    onSymbolSearch: handleSymbolSearch,
    onSymbolSelect: handleSymbolSelect,
    onCreateCustomAsset: handleCreateCustomAsset,
    enableSymbolEditing,
  });

  // Handle data changes from inline editing
  const handleDataChange = useCallback(
    (nextData: HoldingsRow[]) => {
      onDataChange(nextData);
    },
    [onDataChange],
  );

  // Initialize data grid
  const dataGrid = useDataGrid<HoldingsRow>({
    data: rows,
    columns,
    getRowId: (row) => String(row.rowIndex),
    enableRowSelection: false,
    enableSorting: false,
    enableColumnFilters: false,
    enableSearch: false,
    enablePaste: true,
    onDataChange: handleDataChange,
    initialState: {
      columnPinning: { left: ["status"] },
    },
  });

  return (
    <>
      <DataGrid {...dataGrid} stretchColumns height="calc(100vh - 420px)" className="text-sm" />

      <CreateCustomAssetDialog
        open={customAssetDialog.open}
        onOpenChange={(open) => {
          if (!open) {
            setCustomAssetDialog({ open: false, rowIndex: -1, symbol: "" });
          }
        }}
        onAssetCreated={handleCustomAssetCreated}
        defaultSymbol={customAssetDialog.symbol}
        defaultCurrency={
          customAssetDialog.rowIndex >= 0
            ? (rows[customAssetDialog.rowIndex]?.currency ?? fallbackCurrency)
            : fallbackCurrency
        }
      />
    </>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Phone list
// ─────────────────────────────────────────────────────────────────────────────

export interface HoldingsReviewListProps {
  rows: HoldingsRow[];
  onDataChange: (nextRows: HoldingsRow[]) => void;
  /** The account the snapshot goes into, named on each card. */
  accountId?: string | null;
}

const getHoldingsRowKey = (row: HoldingsRow) => row.rowIndex;

/**
 * The holdings grid as phone cards. A tap edits what the grid edits: quantity,
 * average cost and currency.
 */
export function HoldingsReviewList({ rows, onDataChange, accountId }: HoldingsReviewListProps) {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const { formatQuantity } = useNumberFormatting();
  const { formatPrice } = useAmountFormatting();
  const { accounts } = useAccounts({ filterActive: true, includeArchived: false });
  const accountName = accounts.find((account) => account.id === accountId)?.name;
  const [editor, setEditor] = useState<{ row: HoldingsRow | null; open: boolean; key: number }>({
    row: null,
    open: false,
    key: 0,
  });

  const renderCard = (row: HoldingsRow) => {
    const quantity = parseDraftNumber(row.quantity);
    const avgCost = parseDraftNumber(row.avgCost);
    const amount = row.isCash
      ? quantity
      : quantity !== null && avgCost !== null
        ? quantity * avgCost
        : null;
    // A snapshot's date is a calendar day: no timezone may move it.
    const meta: ReactNode[] = [
      isValid(parseISO(row.date))
        ? formatCalendarDate(row.date, { dateStyle: "medium" })
        : row.date,
    ];
    if (!row.isCash && row.quantity) {
      meta.push(
        t("activity:import.phone.review.shares", {
          count: quantity ?? 0,
          quantity: quantity !== null ? formatQuantity(quantity) : row.quantity,
        }),
      );
    }
    if (!row.isCash && row.avgCost) {
      meta.push(
        `${t("activity:import.columns.avgCost")} ${avgCost !== null ? formatPrice(avgCost, row.currency) : row.avgCost}`,
      );
    }
    return (
      <ReviewRowCard
        avatarSymbol={row.isCash ? "$CASH" : row.symbol}
        title={row.isCash ? t("activity:table.cash") : row.symbol}
        amount={
          amount === null ? (
            <span className="text-muted-foreground">—</span>
          ) : (
            <AmountDisplay value={amount} currency={row.currency} />
          )
        }
        subtitle={accountName}
        meta={meta}
        line={row.rowIndex + 1}
        onOpen={() => setEditor((current) => ({ row, open: true, key: current.key + 1 }))}
      />
    );
  };

  return (
    <>
      <VirtualReviewCards items={rows} getKey={getHoldingsRowKey} renderItem={renderCard} />
      <HoldingsRowEditor
        key={editor.key}
        row={editor.row}
        open={editor.open}
        onOpenChange={(open) => setEditor((current) => ({ ...current, open }))}
        onSave={(edited) =>
          onDataChange(rows.map((row) => (row.rowIndex === edited.rowIndex ? edited : row)))
        }
      />
    </>
  );
}

function HoldingsRowEditor({
  row,
  open,
  onOpenChange,
  onSave,
}: {
  row: HoldingsRow | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSave: (row: HoldingsRow) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(row);
  // Number fields whose text isn't a number yet; Save waits for them
  const [unparsed, setUnparsed] = useState<ReadonlySet<string>>(() => new Set());
  if (!row || !draft) return null;

  const setNumber = (field: "quantity" | "avgCost", value: string | undefined) => {
    setUnparsed((current) => {
      if (current.has(field) === (value === undefined)) return current;
      const next = new Set(current);
      if (value === undefined) next.add(field);
      else next.delete(field);
      return next;
    });
    if (value !== undefined) setDraft({ ...draft, [field]: value });
  };

  const handleSave = () => {
    if (
      draft.quantity !== row.quantity ||
      draft.avgCost !== row.avgCost ||
      draft.currency !== row.currency
    ) {
      onSave(draft);
    }
    onOpenChange(false);
  };

  return (
    <ReviewEditorSheet
      open={open}
      onOpenChange={onOpenChange}
      title={t("activity:import.phone.review.editTitle")}
      description={`${row.isCash ? t("activity:table.cash") : row.symbol} · ${t("activity:import.phone.review.line", { line: row.rowIndex + 1 })}`}
      footer={
        <Button
          type="button"
          className="flex-1 font-medium"
          onClick={handleSave}
          disabled={unparsed.size > 0}
        >
          <Icons.Check className="me-2 h-4 w-4" aria-hidden="true" />
          {t("common:save")}
        </Button>
      }
    >
      <FormRowGroup>
        <EditorNumberRow
          label={t("activity:import.columns.quantity")}
          value={draft.quantity}
          onChange={(quantity) => setNumber("quantity", quantity)}
        />
        <EditorNumberRow
          label={t("activity:import.columns.avgCost")}
          value={draft.avgCost}
          onChange={(avgCost) => setNumber("avgCost", avgCost)}
        />
        <EditorCurrencyRow
          label={t("activity:import.columns.currency")}
          value={draft.currency}
          onChange={(currency) => setDraft({ ...draft, currency })}
        />
      </FormRowGroup>
    </ReviewEditorSheet>
  );
}

export default HoldingsDataGrid;
