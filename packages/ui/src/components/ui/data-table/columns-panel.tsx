import type { Column, Table } from "@tanstack/react-table";
import { GripVertical } from "lucide-react";
import { motion, Reorder, useDragControls } from "motion/react";
import { useId } from "react";
import { useTranslation } from "react-i18next";
import { cn } from "../../../lib/utils";
import { Button } from "../button";
import { Checkbox } from "../checkbox";
import { Icons } from "../icons";
import { Popover, PopoverContent, PopoverTitle, PopoverTrigger } from "../popover";
import { moveColumn } from "./column-order";

/** Something the rows can show or leave out that is not a column of its own. */
interface ColumnsPanelOption {
  id: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}

interface ColumnsPanelProps<TData> {
  /** Its `columnOrder` state must list every column; see `mergeColumnOrder`. */
  table: Table<TData>;
  /** The button that opens the panel, with its content. */
  trigger: React.ReactElement;
  /** Columns to list, in any order. */
  columnIds: readonly string[];
  /** Listed columns that keep their place. */
  fixedColumnIds?: readonly string[];
  getLabel: (column: Column<TData, unknown>) => string;
  /** A saved order exists, so it can be reset. */
  hasCustomColumnOrder: boolean;
  /** What a column shows inside its cells, listed under that column's name. */
  cellOptions?: { label: string; options: readonly ColumnsPanelOption[] };
}

/** Shows, hides and orders a table's columns. Each change applies at once. */
export function ColumnsPanel<TData>({
  table,
  trigger,
  columnIds,
  fixedColumnIds = [],
  getLabel,
  hasCustomColumnOrder,
  cellOptions,
}: ColumnsPanelProps<TData>) {
  const { t } = useTranslation();
  const columnOrder = table.getState().columnOrder;
  const columns = [...columnIds]
    .sort((a, b) => columnOrder.indexOf(a) - columnOrder.indexOf(b))
    .map((id) => table.getColumn(id))
    .filter((column) => column !== undefined);
  // Pinned columns stay at their edge of the table, so a column moves within its group.
  const groups = (["left", false, "right"] as const)
    .map((pinned) => ({
      pinned,
      columns: columns.filter((column) => column.getIsPinned() === pinned),
    }))
    .filter((group) => group.columns.length > 0);

  return (
    <Popover>
      <PopoverTrigger render={trigger} />
      <PopoverContent align="end" className="flex w-64 flex-col overflow-hidden p-0">
        <PopoverTitle className="shrink-0 border-b px-3 py-2 text-xs">
          {t("ui:dataTable.columns", "Columns")}
        </PopoverTitle>
        <motion.div layoutScroll className="min-h-0 flex-1 overflow-y-auto p-1">
          {groups.map(({ pinned, columns: groupColumns }, groupIndex) => {
            const fixed = groupColumns.filter((column) => fixedColumnIds.includes(column.id));
            const movable = groupColumns.filter((column) => !fixedColumnIds.includes(column.id));
            const movableIds = movable.map((column) => column.id);
            // Placed next to its new neighbour, so columns not listed here keep their places.
            const move = (id: string, ids: string[]) => {
              const from = movableIds.indexOf(id);
              const to = ids.indexOf(id);
              if (to === from) return;
              table.setColumnOrder(
                to < from
                  ? moveColumn(columnOrder, id, ids[to + 1], "before")
                  : moveColumn(columnOrder, id, ids[to - 1], "after"),
              );
            };

            return (
              <div key={String(pinned)} className={cn(groupIndex > 0 && "mt-1 border-t pt-1")}>
                {pinned && (
                  <div className="text-muted-foreground px-2 py-1 text-xs">
                    {t("ui:dataTable.pinnedColumns", "Pinned")}
                  </div>
                )}
                {fixed.map((column) => (
                  <div key={column.id} className="flex min-h-8 items-center ps-7">
                    <ColumnToggle column={column} label={getLabel(column)} />
                  </div>
                ))}
                <ColumnGroup
                  columns={movable}
                  getLabel={getLabel}
                  onMove={(id, step) => {
                    const ids = movableIds.filter((other) => other !== id);
                    ids.splice(movableIds.indexOf(id) + step, 0, id);
                    move(id, ids);
                  }}
                  onReorder={(ids, movedId) => move(movedId, ids)}
                />
              </div>
            );
          })}
          {cellOptions && cellOptions.options.length > 0 && (
            <div role="group" aria-label={cellOptions.label} className="mt-1 border-t pt-1">
              <div className="text-muted-foreground px-2 py-1 text-xs">{cellOptions.label}</div>
              {cellOptions.options.map((option) => (
                <div key={option.id} className="flex min-h-8 items-center ps-7">
                  <Toggle label={option.label} checked={option.checked} onCheckedChange={option.onChange} />
                </div>
              ))}
            </div>
          )}
        </motion.div>
        <div className="shrink-0 border-t p-1">
          <Button
            variant="ghost"
            size="sm"
            className="w-full justify-start gap-2 px-2 text-xs"
            disabled={!hasCustomColumnOrder}
            onClick={() => table.setColumnOrder([])}
          >
            <Icons.RotateCcw className="h-3.5 w-3.5" />
            {t("ui:dataTable.resetColumnOrder", "Reset column order")}
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}

function ColumnGroup<TData>({
  columns,
  getLabel,
  onMove,
  onReorder,
}: {
  columns: Column<TData, unknown>[];
  getLabel: (column: Column<TData, unknown>) => string;
  onMove: (id: string, step: -1 | 1) => void;
  onReorder: (ids: string[], movedId: string) => void;
}) {
  return (
    <Reorder.Group axis="y" values={columns.map((column) => column.id)} onReorder={onReorder}>
      {columns.map((column, index) => (
        <ColumnRow
          key={column.id}
          column={column}
          label={getLabel(column)}
          isFirst={index === 0}
          isLast={index === columns.length - 1}
          onMove={(step) => onMove(column.id, step)}
        />
      ))}
    </Reorder.Group>
  );
}

function ColumnRow<TData>({
  column,
  label,
  isFirst,
  isLast,
  onMove,
}: {
  column: Column<TData, unknown>;
  label: string;
  isFirst: boolean;
  isLast: boolean;
  onMove: (step: -1 | 1) => void;
}) {
  const { t } = useTranslation();
  const controls = useDragControls();

  return (
    <Reorder.Item
      value={column.id}
      dragListener={false}
      dragControls={controls}
      // The row's own controls take focus, so the row is not a tab stop itself.
      tabIndex={undefined}
      className="bg-popover hover:bg-muted/50 flex min-h-8 items-center rounded-md select-none"
    >
      {/* Keyboards and screen readers use the buttons. touch-none keeps the list from
          scrolling under the finger. */}
      <span
        aria-hidden="true"
        data-slot="column-grip"
        className="text-muted-foreground flex h-8 w-7 shrink-0 cursor-grab touch-none items-center justify-center active:cursor-grabbing"
        onPointerDown={(event) => controls.start(event)}
      >
        <GripVertical className="h-3.5 w-3.5" />
      </span>
      <ColumnToggle column={column} label={label} />
      <Button
        variant="ghost"
        size="icon"
        className="text-muted-foreground size-7 shrink-0"
        disabled={isFirst}
        aria-label={t("ui:dataTable.moveColumnUp", { column: label, defaultValue: "Move {{column}} up" })}
        onClick={() => onMove(-1)}
      >
        <Icons.ChevronUp className="h-3.5 w-3.5" />
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="text-muted-foreground size-7 shrink-0"
        disabled={isLast}
        aria-label={t("ui:dataTable.moveColumnDown", { column: label, defaultValue: "Move {{column}} down" })}
        onClick={() => onMove(1)}
      >
        <Icons.ChevronDown className="h-3.5 w-3.5" />
      </Button>
    </Reorder.Item>
  );
}

function ColumnToggle<TData>({ column, label }: { column: Column<TData, unknown>; label: string }) {
  return (
    <Toggle
      label={label}
      checked={column.getIsVisible()}
      disabled={!column.getCanHide()}
      onCheckedChange={(checked) => column.toggleVisibility(checked)}
    />
  );
}

function Toggle({
  label,
  checked,
  disabled,
  onCheckedChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (checked: boolean) => void;
}) {
  const id = useId();
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2">
      <Checkbox id={id} checked={checked} disabled={disabled} onCheckedChange={(next) => onCheckedChange(next)} />
      <label htmlFor={id} className="min-w-0 flex-1 cursor-pointer truncate py-1.5 text-xs">
        {label}
      </label>
    </div>
  );
}
