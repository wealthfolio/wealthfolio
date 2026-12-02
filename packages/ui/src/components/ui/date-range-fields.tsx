import { CalendarDate } from "@internationalized/date";
import * as React from "react";
import { useTranslation } from "react-i18next";

import { cn } from "../../lib/utils";
import { DatePickerInput } from "./date-picker-input";
import { Icons } from "./icons";

/** Same shape as react-day-picker's `DateRange`, so either side may be open. */
export interface DateRangeFieldsValue {
  from: Date | undefined;
  to?: Date | undefined;
}

interface DateRangeFieldsProps {
  value: DateRangeFieldsValue | undefined;
  /** Called with each complete, ordered range; `undefined` once both dates are cleared. */
  onChange: (next: DateRangeFieldsValue | undefined) => void;
  /** "inline" sits in a filter toolbar; "stacked" puts each field under its label. */
  layout?: "inline" | "stacked";
  disabled?: boolean;
  className?: string;
}

type Side = "from" | "to";

function isSameDay(a: Date | undefined, b: Date | undefined) {
  if (!a || !b) return a === b;
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

function toCalendarDate(date: Date | undefined) {
  return date ? new CalendarDate(date.getFullYear(), date.getMonth() + 1, date.getDate()) : undefined;
}

/**
 * Start and end dates, each typed or picked from a calendar. A date applies as
 * soon as it is complete: the field reports every year digit as it is typed
 * (year 2, 20, 202…), so years before 1000 count as still being typed.
 */
export function DateRangeFields({ value, onChange, layout = "inline", disabled, className }: DateRangeFieldsProps) {
  const { t } = useTranslation();
  const from = value?.from;
  const to = value?.to;

  // What each field shows, which may run ahead of the applied range while a
  // date is being typed or is out of order.
  const [draft, setDraft] = React.useState({ from, to });
  const [applied, setApplied] = React.useState({ from, to });
  if (!isSameDay(applied.from, from) || !isSameDay(applied.to, to)) {
    setApplied({ from, to });
    setDraft({ from, to });
  }

  const handleChange = (side: Side, date: Date | undefined) => {
    setDraft((current) => ({ ...current, [side]: date }));
    if (date && date.getFullYear() < 1000) return;
    const next = { from, to, [side]: date };
    if (next.from && next.to && next.from > next.to) return;
    if (isSameDay(next.from, from) && isSameDay(next.to, to)) return;
    onChange(next.from || next.to ? { from: next.from, to: next.to } : undefined);
  };

  const clear = () => {
    setDraft({ from: undefined, to: undefined });
    onChange(undefined);
  };

  const startLabel = t("ui:dateRange.start", "Start");
  const endLabel = t("ui:dateRange.end", "End");
  const stacked = layout === "stacked";
  const clearLabel = t("ui:dateRange.clear", "Clear");
  const labelClassName = cn("text-muted-foreground text-xs font-medium", stacked && "text-sm");

  const fields: { side: Side; label: string; min?: CalendarDate; max?: CalendarDate }[] = [
    { side: "from", label: startLabel, max: toCalendarDate(to) },
    { side: "to", label: endLabel, min: toCalendarDate(from) },
  ];

  return (
    <div
      className={cn(stacked ? "flex flex-col gap-3" : "flex flex-wrap items-center gap-x-2 gap-y-1", className)}
      data-testid="date-range-fields"
    >
      {fields.map(({ side, label, min, max }) => (
        <div key={side} className={cn("flex items-center gap-1.5", stacked && "flex-col items-stretch")}>
          <span aria-hidden="true" className={labelClassName}>
            {label}
          </span>
          <DatePickerInput
            aria-label={label}
            value={draft[side]}
            onChange={(date) => handleChange(side, date)}
            minValue={min}
            maxValue={max}
            disabled={disabled}
            appearance={stacked ? "field" : "filter"}
            openOnFieldPress
            className="data-invalid:*:text-destructive"
          />
        </div>
      ))}
      {(from || to || draft.from || draft.to) && (
        <button
          type="button"
          onClick={clear}
          disabled={disabled}
          aria-label={stacked ? undefined : clearLabel}
          className={cn(
            "text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-ring flex h-8 items-center justify-center gap-1.5 rounded-md text-sm outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid",
            stacked ? "self-start px-2" : "w-8",
          )}
        >
          <Icons.Close size={14} aria-hidden="true" />
          {stacked && clearLabel}
        </button>
      )}
    </div>
  );
}
