import type { ColumnDef } from "@tanstack/react-table";

interface DescribedRow {
  description?: string | null;
}

/**
 * The statement's text as a read-only grid column. The select cell is the
 * one variant the grid can disable per cell, so the editor never opens; a
 * paste or delete reaches only the grid's tracked fields, which leave the
 * description out, and no activity update carries it.
 */
export function descriptionColumn<TRow extends DescribedRow>(header: string): ColumnDef<TRow> {
  return {
    id: "description",
    accessorFn: (row) => row.description ?? "",
    header,
    size: 220,
    enableSorting: false,
    meta: {
      getRenderKey: (row: TRow) => row.description ?? "",
      cell: {
        variant: "select",
        options: (row: unknown) => {
          const description = (row as DescribedRow).description;
          return description ? [{ value: description, label: description }] : [];
        },
        isDisabled: () => true,
        valueRenderer: (value: string) => (
          <span data-slot="grid-cell-content" dir="auto" className="truncate text-sm">
            {value}
          </span>
        ),
      },
    },
  };
}
