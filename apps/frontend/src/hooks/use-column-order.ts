import type { ColumnDef, ColumnOrderState } from "@tanstack/react-table";
import { mergeColumnOrder } from "@wealthfolio/ui";
import { useMemo } from "react";

import { usePersistentState } from "@/hooks/use-persistent-state";

/** The user's order for a table's columns, remembered under `storageKey`. */
export function useColumnOrder<TRow>(columns: ColumnDef<TRow>[], storageKey: string) {
  const [savedOrder, setColumnOrder] = usePersistentState<ColumnOrderState>(storageKey, []);
  const columnOrder = useMemo(() => {
    const ids = columns
      .map((column) => column.id ?? ("accessorKey" in column ? String(column.accessorKey) : ""))
      .filter(Boolean);
    return mergeColumnOrder(ids, savedOrder);
  }, [columns, savedOrder]);

  return { columnOrder, setColumnOrder, hasCustomColumnOrder: savedOrder.length > 0 };
}
