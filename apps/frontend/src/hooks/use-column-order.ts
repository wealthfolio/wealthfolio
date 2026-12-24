import type { ColumnDef, ColumnOrderState } from "@tanstack/react-table";
import { mergeColumnOrder } from "@wealthfolio/ui";
import { useMemo } from "react";

import { usePersistentState } from "@/hooks/use-persistent-state";

/** The user's order for a table's columns, remembered under `storageKey`. */
export function useColumnOrder<TRow>(columns: ColumnDef<TRow>[], storageKey: string) {
  const [savedOrder, setColumnOrder] = usePersistentState<ColumnOrderState>(storageKey, []);
  // Compared by id: some tables rebuild their columns on every render.
  const columnIds = JSON.stringify(
    columns
      .map((column) => column.id ?? ("accessorKey" in column ? String(column.accessorKey) : ""))
      .filter(Boolean),
  );
  const columnOrder = useMemo(
    () => mergeColumnOrder(JSON.parse(columnIds) as string[], savedOrder),
    [columnIds, savedOrder],
  );

  return { columnOrder, setColumnOrder, hasCustomColumnOrder: savedOrder.length > 0 };
}
