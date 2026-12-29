import type { ColumnDef, ColumnPinningState } from "@tanstack/react-table";
import { useMemo, useState } from "react";

import { useColumnOrder } from "@/hooks/use-column-order";
import { PINNED_COLUMNS } from "./activity-utils";

/**
 * The order and pinning of an edit grid's columns. The order is remembered; pinning
 * lasts as long as the grid is open.
 */
export function useGridColumnLayout<TRow>(columns: ColumnDef<TRow>[], storageKey: string) {
  const order = useColumnOrder(columns, storageKey);
  const { columnOrder } = order;
  const [pinning, setColumnPinning] = useState<ColumnPinningState>({
    left: [...PINNED_COLUMNS.left],
    right: [...PINNED_COLUMNS.right],
  });

  // The table lays pinned columns out in the order they are listed here, not in columnOrder.
  const columnPinning = useMemo<ColumnPinningState>(() => {
    const inOrder = (ids: string[] = []) =>
      [...ids].sort((a, b) => columnOrder.indexOf(a) - columnOrder.indexOf(b));
    return { left: inOrder(pinning.left), right: inOrder(pinning.right) };
  }, [columnOrder, pinning]);

  return { ...order, columnPinning, setColumnPinning };
}
