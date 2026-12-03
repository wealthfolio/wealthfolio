import { CalendarDate, getLocalTimeZone, today } from "@internationalized/date";
import * as React from "react";
import { useTranslation } from "react-i18next";

import { cn } from "../../lib/utils";
import { Calendar, type CalendarRangeHighlight } from "./calendar-rac";
import { DateTextField } from "./date-text-field";

/** Same shape as react-day-picker's `DateRange`, so either side may be open. */
export interface DateRangePanelValue {
  from: Date | undefined;
  to?: Date | undefined;
}

interface DateRangePanelProps {
  value: DateRangePanelValue | undefined;
  /** Called with each ordered range the user completes; `undefined` once both dates are cleared. */
  onChange: (next: DateRangePanelValue | undefined) => void;
  /** Called once a range is picked in the calendar, so its popover can close. */
  onPicked?: () => void;
  /** Whether a range may keep one end only; otherwise it needs both dates. */
  allowOpenEnded?: boolean;
  /** Labels of the two fields; "Start" and "End" by default. */
  labels?: { start: string; end: string };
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
 * Start and End fields over one calendar. A date typed in full applies at
 * once. In the calendar a first click picks the start and a second the end,
 * the same day twice for that day alone; once the End field has been used, a
 * click sets only the end, unless the day falls before the start. With open
 * ends allowed, a single click left when the panel closes becomes the start.
 */
export function DateRangePanel({
  value,
  onChange,
  onPicked,
  allowOpenEnded = false,
  labels,
  className,
}: DateRangePanelProps) {
  const { t } = useTranslation();
  const id = React.useId();
  const from = value?.from;
  const to = value?.to;

  // What each field shows, which may run ahead of the applied range while a
  // date is out of order.
  const [draft, setDraft] = React.useState({ from, to });
  const [applied, setApplied] = React.useState({ from, to });
  if (!isSameDay(applied.from, from) || !isSameDay(applied.to, to)) {
    setApplied({ from, to });
    setDraft({ from, to });
  }

  const [focused, setFocused] = React.useState<CalendarDate>(
    () => toCalendarDate(from ?? to) ?? today(getLocalTimeZone()),
  );
  const [activeSide, setActiveSide] = React.useState<Side>("from");

  const apply = (next: { from: Date | undefined; to: Date | undefined }) => {
    if (isAfter(next.from, next.to)) return false;
    if (!allowOpenEnded && !!next.from !== !!next.to) return false;
    if (isSameDay(next.from, from) && isSameDay(next.to, to)) return true;
    onChange(next.from || next.to ? { from: next.from, to: next.to } : undefined);
    return true;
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
  const handleTyped = (side: Side, date: Date | undefined) => {
    const next = { ...draft, [side]: date };
    setPending(null);
    setDraft(next);
    apply(next);
  };

  const pickRange = (next: { from: Date | undefined; to: Date | undefined }) => {
    setPending(null);
    setDraft(next);
    if (apply(next)) onPicked?.();
  };

  const pickDay = (value: CalendarDate) => {
    const day = value.toDate(getLocalTimeZone());
    const start = pendingRef.current;
    if (start ? day >= start : activeSide === "to" && !!from && day >= from) {
      pickRange({ from: start ?? from, to: day });
      return;
    }
    setPending(day);
  };

  // Closed after a single click, that day becomes the start where a range may
  // keep one end; the end stays if it still follows.
  const keepPendingStart = () => {
    const start = pendingRef.current;
    if (!start || !allowOpenEnded) return;
    apply({ from: start, to: to && to >= start ? to : undefined });
  };
  const closeRef = React.useRef(keepPendingStart);
  closeRef.current = keepPendingStart;
  React.useEffect(() => () => closeRef.current(), []);

  const pending = toCalendarDate(pendingStart ?? undefined);
  const anchor = pending ?? (activeSide === "to" ? toCalendarDate(from) : undefined);
  const preview = anchor && hovered && hovered.compare(anchor) >= 0 ? hovered : null;
  const highlight: CalendarRangeHighlight = pending
    ? { start: pending, end: preview, onHoverChange: setHovered }
    : {
        start: toCalendarDate(from) ?? null,
        end: preview ?? toCalendarDate(to) ?? null,
        onHoverChange: setHovered,
      };

  const reversed = isAfter(draft.from, draft.to);
  const fields: { side: Side; label: string; isInvalid: boolean }[] = [
    { side: "from", label: labels?.start ?? t("ui:dateRange.start", "Start"), isInvalid: reversed },
    { side: "to", label: labels?.end ?? t("ui:dateRange.end", "End"), isInvalid: reversed },
  ];

  return (
    <div
      className={cn("space-y-3", className)}
      // Pressing the calendar leaves the focus in the field being typed in.
      onMouseDown={(event) => {
        if (!(event.target as Element).closest("input")) event.preventDefault();
      }}
    >
      <div className="grid grid-cols-2 gap-3">
        {fields.map(({ side, label, isInvalid }) => (
          <div key={side} className="min-w-0 space-y-1">
            <label htmlFor={`${id}-${side}`} className="text-muted-foreground text-xs">
              {label}
            </label>
            <DateTextField
              id={`${id}-${side}`}
              value={draft[side]}
              onChange={(date) => handleTyped(side, date)}
              onTypedMonth={setFocused}
              onFocus={() => setActiveSide(side)}
              isInvalid={isInvalid}
            />
          </div>
        ))}
      </div>
      <div className="flex justify-center">
        <Calendar
          aria-label={t("ui:dateRange.pick", "Pick a date range")}
          keepFieldFocus
          value={null}
          focusedValue={focused}
          onFocusChange={setFocused}
          onChange={(day) => pickDay(day as CalendarDate)}
          rangeHighlight={highlight}
        />
      </div>
    </div>
  );
}
