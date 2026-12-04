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
  /** The seed range until the first edit, when the panel takes ownership of its draft. */
  defaultValue: DateRangePanelValue | undefined;
  /** Called with the draft after each edit. */
  onChange: (draft: DateRangePanelDraft) => void;
  /** Called on Enter in a field while the draft can be applied. */
  onSubmit?: () => void;
  /** Whether a range may keep one end only; otherwise it needs both dates. */
  allowOpenEnded?: boolean;
  /** Months shown side by side in the calendar. */
  visibleMonths?: 1 | 2;
  /** A focused endpoint can be edited independently. */
  independentEndpoints?: boolean;
  /** Show separate month and year navigation buttons above the days. */
  directMonthYearJumps?: boolean;
  /** An alternate calendar shown in the same space, with a way to draft a whole period. */
  renderCalendarPane?: (
    focusedDate: CalendarDate,
    selectRange: (range: DateRangePanelValue) => void,
  ) => React.ReactNode;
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
 * that day alone. A focused endpoint can also target the next calendar pick.
 */
export function DateRangePanel({
  defaultValue,
  onChange,
  onSubmit,
  allowOpenEnded = false,
  visibleMonths = 1,
  independentEndpoints = false,
  directMonthYearJumps = independentEndpoints,
  renderCalendarPane,
  labels,
  className,
}: DateRangePanelProps) {
  const { t } = useTranslation();
  const id = React.useId();
  const timeZone = getLocalTimeZone();

  const [editedDraft, setDraft] = React.useState<Draft>();
  const draft = editedDraft ?? { from: defaultValue?.from, to: defaultValue?.to };
  // Fields holding text that does not read as a date, such as a date half typed.
  const [unreadable, setUnreadable] = React.useState<Record<Side, boolean>>({ from: false, to: false });
  // Bumped when a calendar click rewrites both fields, even with an unchanged date.
  // After a first click in the calendar, the next one at or after it is the end.
  const [calendarSelection, setCalendarSelection] = React.useState({ from: 0, to: 0 });
  const [calendarRevision, setCalendarRevision] = React.useState(0);
  const [awaitingEnd, setAwaitingEnd] = React.useState(false);
  const [activeSide, setActiveSide] = React.useState<Side>();
  const [hovered, setHovered] = React.useState<CalendarDate | null>(null);
  const [focusedDate, setFocused] = React.useState<CalendarDate>();
  const focused = focusedDate ?? toCalendarDate(defaultValue?.from ?? defaultValue?.to) ?? today(timeZone);

  const update = (next: Draft, nextUnreadable: Record<Side, boolean>) => {
    setDraft(next);
    setUnreadable(nextUnreadable);
    onChange({
      range: next.from || next.to ? { from: next.from, to: next.to } : undefined,
      canApply: canApplyDateRange(next, allowOpenEnded, nextUnreadable.from || nextUnreadable.to),
    });
  };

  const selectRange = (range: DateRangePanelValue) => {
    const focusedDate = toCalendarDate(range.from ?? range.to);
    if (focusedDate) setFocused(focusedDate);
    setCalendarRevision((revision) => revision + 1);
    setCalendarSelection((selection) => ({ from: selection.from + 1, to: selection.to + 1 }));
    setActiveSide(undefined);
    setAwaitingEnd(false);
    setHovered(null);
    update({ from: range.from, to: range.to }, { from: false, to: false });
  };

  const handleTyped = (side: Side, date: Date | undefined | "unreadable") => {
    setAwaitingEnd(false);
    if (date === "unreadable") {
      update(draft, { ...unreadable, [side]: true });
    } else {
      update({ ...draft, [side]: date }, { ...unreadable, [side]: false });
    }
  };

  const pickDay = (value: CalendarDate) => {
    const day = value.toDate(timeZone);
    if (independentEndpoints && activeSide) {
      setCalendarSelection((selection) => ({ ...selection, [activeSide]: selection[activeSide] + 1 }));
      setAwaitingEnd(false);
      update({ ...draft, [activeSide]: day }, { ...unreadable, [activeSide]: false });
      return;
    }
    const from = draft.from;
    const pickingEnd = from ? day >= from && (awaitingEnd || activeSide === "to") : activeSide === "to";
    setCalendarSelection((selection) => ({ from: selection.from + 1, to: selection.to + 1 }));
    setAwaitingEnd(!pickingEnd);
    update(pickingEnd ? { from, to: day } : { from: day, to: undefined }, { from: false, to: false });
  };

  const from = toCalendarDate(draft.from);
  const to = toCalendarDate(draft.to);
  const anchor = awaitingEnd || (!independentEndpoints && activeSide === "to") ? from : undefined;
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

  const calendarPane = renderCalendarPane?.(focused, selectRange);
  return (
    <div className={cn("space-y-3", className)}>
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
              resetKey={calendarSelection[side]}
              onTypedMonth={setFocused}
              onFocus={() => {
                setActiveSide(side);
                if (independentEndpoints) {
                  setAwaitingEnd(false);
                  const picked = toCalendarDate(draft[side]);
                  if (picked) setFocused(picked);
                }
              }}
              onKeyDown={(event) => handleKeyDown(side, event)}
              isInvalid={reversed}
              className={independentEndpoints && activeSide === side && !reversed ? "border-ring" : undefined}
            />
          </div>
        ))}
      </div>
      {independentEndpoints && reversed && (
        <p role="alert" className="text-destructive text-xs">
          {t("ui:dateRange.reversed")}
        </p>
      )}
      {/* Reserve room for the alternate pane when a month has fewer weeks. */}
      <div
        className={cn(
          "grid items-start justify-items-center",
          renderCalendarPane && (visibleMonths === 2 ? "min-h-60.5" : "min-h-66.5"),
        )}
      >
        <div
          className={cn("col-start-1 row-start-1", calendarPane && "invisible")}
          aria-hidden={calendarPane ? true : undefined}
          inert={!!calendarPane}
          // Pressing the day calendar leaves focus in the field being typed in.
          onMouseDown={(event) => event.preventDefault()}
        >
          <Calendar
            key={calendarRevision}
            aria-label={t("ui:dateRange.pick", "Pick a date range")}
            keepFieldFocus
            value={null}
            focusedValue={focused}
            onFocusChange={setFocused}
            onChange={(day) => pickDay(day as CalendarDate)}
            rangeHighlight={highlight}
            visibleMonths={visibleMonths}
            directMonthYearJumps={directMonthYearJumps}
          />
        </div>
        {calendarPane && <div className="col-start-1 row-start-1 w-full">{calendarPane}</div>}
      </div>
    </div>
  );
}
