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

/** The range being edited, and whether it can be applied as it stands. */
export interface DateRangePanelDraft {
  range: DateRangePanelValue | undefined;
  /** Ordered, readable in both fields, and with both dates unless open ends are allowed. */
  canApply: boolean;
}

interface DateRangePanelProps {
  /** The range the panel opens with; edits stay a draft until the caller applies them. */
  defaultValue: DateRangePanelValue | undefined;
  /** Called with the draft after each edit. */
  onChange: (draft: DateRangePanelDraft) => void;
  /** Called on Enter in a field while the draft can be applied. */
  onSubmit?: () => void;
  /** Whether a range may keep one end only; otherwise it needs both dates. */
  allowOpenEnded?: boolean;
  /** Months shown side by side in the calendar. */
  visibleMonths?: 1 | 2;
  /** Labels of the two fields; "Start" and "End" by default. */
  labels?: { start: string; end: string };
  className?: string;
}

type Side = "from" | "to";
interface Draft {
  from: Date | undefined;
  to: Date | undefined;
}

function isAfter(a: Date | undefined, b: Date | undefined) {
  return !!a && !!b && a > b;
}

function toCalendarDate(date: Date | undefined) {
  return date ? new CalendarDate(date.getFullYear(), date.getMonth() + 1, date.getDate()) : undefined;
}

/** Whether `draft` can be applied: ordered, readable, and with the ends it needs. */
export function canApplyDateRange(draft: DateRangePanelValue | undefined, allowOpenEnded: boolean, unreadable = false) {
  const from = draft?.from;
  const to = draft?.to;
  const hasEnds = allowOpenEnded ? !!from || !!to : !!from && !!to;
  return hasEnds && !unreadable && !isAfter(from, to);
}

/**
 * Start and End fields over a calendar, editing a draft range. In the calendar
 * a first click picks the start and a second the end, the same day twice for
 * that day alone; once the End field has been used, a click sets only the end,
 * with no start or one on or before it, and otherwise starts a new range.
 */
export function DateRangePanel({
  defaultValue,
  onChange,
  onSubmit,
  allowOpenEnded = false,
  visibleMonths = 1,
  labels,
  className,
}: DateRangePanelProps) {
  const { t } = useTranslation();
  const id = React.useId();
  const timeZone = getLocalTimeZone();

  const [draft, setDraft] = React.useState<Draft>({ from: defaultValue?.from, to: defaultValue?.to });
  // Fields holding text that does not read as a date, such as a date half typed.
  const [unreadable, setUnreadable] = React.useState<Record<Side, boolean>>({ from: false, to: false });
  // Bumped when a calendar click rewrites both fields, even with an unchanged date.
  const [resetKey, setResetKey] = React.useState(0);
  // After a first click in the calendar, the next one at or after it is the end.
  const [awaitingEnd, setAwaitingEnd] = React.useState(false);
  const [activeSide, setActiveSide] = React.useState<Side>("from");
  const [hovered, setHovered] = React.useState<CalendarDate | null>(null);
  const [focused, setFocused] = React.useState<CalendarDate>(
    () => toCalendarDate(defaultValue?.from ?? defaultValue?.to) ?? today(timeZone),
  );

  const update = (next: Draft, nextUnreadable: Record<Side, boolean>) => {
    setDraft(next);
    setUnreadable(nextUnreadable);
    onChange({
      range: next.from || next.to ? { from: next.from, to: next.to } : undefined,
      canApply: canApplyDateRange(next, allowOpenEnded, nextUnreadable.from || nextUnreadable.to),
    });
  };

  const handleTyped = (side: Side, date: Date | undefined) => {
    setAwaitingEnd(false);
    update({ ...draft, [side]: date }, { ...unreadable, [side]: false });
  };

  const handleReadable = (side: Side, readable: boolean) => {
    update(draft, { ...unreadable, [side]: !readable });
  };

  // A click writes the dates into both fields, replacing what they held.
  const pickDay = (value: CalendarDate) => {
    const day = value.toDate(timeZone);
    const readable = { from: false, to: false };
    const from = draft.from;
    setResetKey((key) => key + 1);
    if (from ? day >= from && (awaitingEnd || activeSide === "to") : activeSide === "to") {
      setAwaitingEnd(false);
      update({ from, to: day }, readable);
      return;
    }
    setAwaitingEnd(true);
    update({ from: day, to: undefined }, readable);
  };

  const from = toCalendarDate(draft.from);
  const to = toCalendarDate(draft.to);
  const anchor = awaitingEnd || activeSide === "to" ? from : undefined;
  const preview = anchor && hovered && hovered.compare(anchor) >= 0 ? hovered : null;
  const highlight: CalendarRangeHighlight = {
    start: from ?? null,
    end: awaitingEnd ? preview : (preview ?? to ?? null),
    onHoverChange: setHovered,
  };

  // Enter applies the draft when it can be; otherwise, from a typed start, it
  // moves on to the end.
  const handleKeyDown = (side: Side, event: React.KeyboardEvent<HTMLInputElement>) => {
    // An Enter that confirms an input method composition is not a submit.
    if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
    event.preventDefault();
    if (canApplyDateRange(draft, allowOpenEnded, unreadable.from || unreadable.to)) {
      onSubmit?.();
    } else if (side === "from" && draft.from && !unreadable.from) {
      document.getElementById(`${id}-to`)?.focus();
    }
  };

  const reversed = isAfter(draft.from, draft.to);
  const fields: { side: Side; label: string }[] = [
    { side: "from", label: labels?.start ?? t("ui:dateRange.start", "Start") },
    { side: "to", label: labels?.end ?? t("ui:dateRange.end", "End") },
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
        {fields.map(({ side, label }) => (
          <div key={side} className="min-w-0 space-y-1">
            <label htmlFor={`${id}-${side}`} className="text-muted-foreground text-xs">
              {label}
            </label>
            <DateTextField
              id={`${id}-${side}`}
              value={draft[side]}
              onChange={(date) => handleTyped(side, date)}
              onReadableChange={(readable) => handleReadable(side, readable)}
              onTypedMonth={setFocused}
              onFocus={() => setActiveSide(side)}
              onKeyDown={(event) => handleKeyDown(side, event)}
              resetKey={resetKey}
              isInvalid={reversed}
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
          visibleMonths={visibleMonths}
        />
      </div>
    </div>
  );
}
