import {
  getCoreRowModel,
  useReactTable,
  type ColumnDef,
  type OnChangeFn,
  type VisibilityState,
} from "@tanstack/react-table";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { useColumnOrder } from "@/hooks/use-column-order";

export type TransactionColumnId = "time" | "name" | "category" | "amount" | "balance";

/** The columns of a list without running balances, in their default order. */
export const DEFAULT_TRANSACTION_COLUMNS: readonly TransactionColumnId[] = [
  "time",
  "name",
  "category",
  "amount",
];

const NO_ROWS: never[] = [];

/**
 * The order and visibility of the transaction list's columns. The list draws its own
 * rows; the table here only holds the columns' state for the Columns panel.
 */
export function useTransactionListColumns({
  hasBalance,
  columnVisibility,
  onColumnVisibilityChange,
}: {
  /** The rows carry a running balance. */
  hasBalance: boolean;
  columnVisibility: VisibilityState;
  onColumnVisibilityChange: OnChangeFn<VisibilityState>;
}) {
  const { t } = useTranslation();
  const columns = useMemo(() => {
    const column = (id: TransactionColumnId, label: string, enableHiding = true) =>
      ({ id, enableHiding, meta: { label } }) satisfies ColumnDef<never>;
    return [
      column("time", t("spending:txTab.time")),
      column("name", t("spending:txTab.nameNotes"), false),
      column("category", t("spending:filters.category")),
      column("amount", t("common:amount"), false),
      ...(hasBalance ? [column("balance", t("activity:table_balance"))] : []),
    ];
  }, [hasBalance, t]);
  const { columnOrder, setColumnOrder, hasCustomColumnOrder } = useColumnOrder(
    columns,
    "spending-list-column-order",
  );
  const table = useReactTable({
    data: NO_ROWS,
    columns,
    getCoreRowModel: getCoreRowModel(),
    onColumnOrderChange: setColumnOrder,
    onColumnVisibilityChange,
    state: { columnOrder, columnVisibility },
  });

  // Kept between renders, so memoized rows rerender only when the columns change.
  const visibleColumns = useMemo(
    () =>
      columnOrder.flatMap((id) => {
        const column = columns.find((candidate) => candidate.id === id);
        return column && columnVisibility[id] !== false ? [column.id] : [];
      }),
    [columns, columnOrder, columnVisibility],
  );

  return {
    table,
    columnIds: columns.map((column) => column.id),
    visibleColumns,
    hasCustomColumnOrder,
  };
}
