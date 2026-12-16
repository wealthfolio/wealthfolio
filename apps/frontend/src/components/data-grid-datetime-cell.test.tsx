import { fireEvent, render, screen } from "@testing-library/react";
import { FormattingProvider } from "@wealthfolio/ui";
import { DateTimeCell } from "@wealthfolio/ui/components/data-grid/data-grid-cell-variants";
import type { Cell, TableMeta } from "@tanstack/react-table";
import { describe, expect, it, vi } from "vitest";

interface TestRow {
  date: Date | string;
}

function renderCell({
  value = new Date("2026-08-18T00:00:00.000Z"),
  isEditing = false,
  onDataUpdate = vi.fn(),
}: {
  value?: TestRow["date"];
  isEditing?: boolean;
  onDataUpdate?: NonNullable<TableMeta<TestRow>["onDataUpdate"]>;
} = {}) {
  const cell = { getValue: () => value } as unknown as Cell<TestRow, unknown>;
  const tableMeta: TableMeta<TestRow> = { onDataUpdate };

  const view = (editing: boolean) => (
    <FormattingProvider locale="en-US" timezone="Asia/Tokyo">
      <DateTimeCell
        cell={cell}
        tableMeta={tableMeta}
        rowIndex={0}
        columnId="date"
        rowHeight="short"
        isEditing={editing}
        isFocused={false}
        isSelected={false}
        isSearchMatch={false}
        isActiveSearchMatch={false}
        readOnly={false}
      />
    </FormattingProvider>
  );

  const { rerender } = render(view(isEditing));
  return { onDataUpdate, stopEditing: () => rerender(view(false)) };
}

describe("DateTimeCell timezone handling", () => {
  it("displays an instant in the configured timezone", () => {
    renderCell();
    expect(screen.getByText("8/18/26, 9:00 AM")).toBeInTheDocument();
  });

  it.each(["blur", "Enter", "Tab", "Escape", "external stop"])(
    "keeps the original timestamp when leaving an unchanged input via %s",
    (action) => {
      const { onDataUpdate, stopEditing } = renderCell({
        isEditing: true,
        value: "2026-08-18T00:00:30.123456+00:00",
      });
      const input = screen.getByDisplayValue("2026-08-18T09:00");
      if (action === "blur") fireEvent.blur(input);
      else if (action !== "external stop") fireEvent.keyDown(input, { key: action });
      stopEditing();

      expect(onDataUpdate).not.toHaveBeenCalled();
    },
  );

  it("preserves seconds when a user changes the time and then restores it", () => {
    const { onDataUpdate } = renderCell({
      isEditing: true,
      value: new Date("2026-08-18T00:00:30.123Z"),
    });
    const input = screen.getByDisplayValue("2026-08-18T09:00");
    fireEvent.change(input, { target: { value: "2026-08-18T10:00" } });
    fireEvent.change(input, { target: { value: "2026-08-18T09:00" } });
    fireEvent.blur(input);
    expect(onDataUpdate).not.toHaveBeenCalled();
  });

  it("discards a changed time on Escape even if the input blurs", () => {
    const { onDataUpdate, stopEditing } = renderCell({ isEditing: true });
    const input = screen.getByDisplayValue("2026-08-18T09:00");
    fireEvent.change(input, { target: { value: "2026-08-18T10:00" } });
    // The grid's native key listener can move focus before React handles bubbling.
    input.addEventListener("keydown", () => input.blur(), { once: true });
    fireEvent.keyDown(input, { key: "Escape" });
    fireEvent.blur(input);
    stopEditing();
    expect(onDataUpdate).not.toHaveBeenCalled();
  });

  it("interprets edited wall-clock time in the configured timezone", () => {
    const onDataUpdate = vi.fn();
    const { stopEditing } = renderCell({ isEditing: true, onDataUpdate });
    const input = screen.getByDisplayValue<HTMLInputElement>("2026-08-18T09:00");

    fireEvent.change(input, { target: { value: "2026-08-18T10:00" } });
    fireEvent.blur(input);

    stopEditing();
    expect(onDataUpdate).toHaveBeenCalledTimes(1);
    const update = onDataUpdate.mock.calls[0]?.[0] as { value: Date };
    expect(update.value.toISOString()).toBe("2026-08-18T01:00:00.000Z");
  });
});
