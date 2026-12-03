import { CalendarDate, getLocalTimeZone } from "@internationalized/date";
import * as React from "react";
import { useTranslation } from "react-i18next";

import { cn } from "../../lib/utils";
import { Calendar, type CalendarRangeHighlight } from "./calendar-rac";
import { DateTextField } from "./date-text-field";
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

function isAfter(a: Date | undefined, b: Date | undefined) {
  return !!a && !!b && a > b;
}

function toCalendarDate(date: Date | undefined) {
  return date ? new CalendarDate(date.getFullYear(), date.getMonth() + 1, date.getDate()) : undefined;
}

/**
 * Start and end dates, each typed or picked from a calendar. A date applies as
 * soon as it is complete.
 *
 * The calendar picks a range in two clicks, start then end,
 * the same day twice for that day alone; nothing applies before the second.
 * Shown from the End field it sets only the end, unless the day falls before
 * the start, which starts a new range. Closed after one click, that day
 * becomes the start and the end stays if it still follows.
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

  const apply = (next: { from: Date | undefined; to: Date | undefined }) => {
    if (next.from && next.to && next.from > next.to) return;
    if (isSameDay(next.from, from) && isSameDay(next.to, to)) return;
    onChange(next.from || next.to ? { from: next.from, to: next.to } : undefined);
  };

  // The start picked by a first click in the calendar, until the end is.
  const [pendingStart, setPendingStart] = React.useState<Date | null>(null);
  const pendingRef = React.useRef<Date | null>(null);
  const [hovered, setHovered] = React.useState<CalendarDate | null>(null);
  const setPending = (date: Date | null) => {
    pendingRef.current = date;
    setPendingStart(date);
  };

  // A typed date pairs with what the other field shows, which may be a date
  // typed there and refused while it was out of order; it also replaces a
  // first click in the calendar.
  const handleChange = (side: Side, date: Date | undefined) => {
    const next = { ...draft, [side]: date };
    setPending(null);
    setDraft(next);
    apply(next);
  };

  const pickRange = (next: { from: Date | undefined; to: Date | undefined }) => {
    setPending(null);
    setDraft(next);
    apply(next);
  };

  const pickDay = (side: Side, value: CalendarDate, close: () => void) => {
    const day = value.toDate(getLocalTimeZone());
    const start = pendingRef.current;
    if (start ? day >= start : side === "to" && (!from || day >= from)) {
      pickRange({ from: start ?? from, to: day });
      close();
      return;
    }
    setPending(day);
  };

  const handleCalendarClose = () => {
    setHovered(null);
    const start = pendingRef.current;
    if (!start) return;
    pickRange({ from: start, to: to && to >= start ? to : undefined });
  };

  const highlightFor = (side: Side): CalendarRangeHighlight => {
    const pending = toCalendarDate(pendingStart ?? undefined);
    const anchor = pending ?? (side === "to" ? toCalendarDate(from) : undefined);
    const preview = anchor && hovered && hovered.compare(anchor) >= 0 ? hovered : null;
    if (pending) return { start: pending, end: preview, onHoverChange: setHovered };
    return {
      start: toCalendarDate(from) ?? null,
      end: preview ?? toCalendarDate(to) ?? null,
      onHoverChange: setHovered,
    };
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

  const fields: { side: Side; label: string }[] = [
    { side: "from", label: startLabel },
    { side: "to", label: endLabel },
  ];

  return (
    <div
      className={cn(stacked ? "flex flex-col gap-3" : "flex flex-wrap items-center gap-x-2 gap-y-1", className)}
      data-testid="date-range-fields"
    >
      {fields.map(({ side, label }) => (
        <div key={side} className={cn("flex items-center gap-1.5", stacked && "flex-col items-stretch")}>
          <span aria-hidden="true" className={labelClassName}>
            {label}
          </span>
          <DateTextField
            aria-label={label}
            value={draft[side]}
            onChange={(date) => handleChange(side, date)}
            disabled={disabled}
            isInvalid={side === "from" ? isAfter(draft.from, to) : isAfter(from, draft.to)}
            emptyMonth={side === "from" ? to : from}
            onCalendarClose={handleCalendarClose}
            appearance={stacked ? "field" : "filter"}
            renderCalendar={({ close, keepFieldFocus, focusedValue, onFocusChange }) => (
              <Calendar
                aria-label={label}
                keepFieldFocus={keepFieldFocus}
                autoFocus={!keepFieldFocus}
                value={null}
                focusedValue={focusedValue}
                onFocusChange={onFocusChange}
                onChange={(day) => pickDay(side, day as CalendarDate, close)}
                rangeHighlight={highlightFor(side)}
              />
            )}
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
