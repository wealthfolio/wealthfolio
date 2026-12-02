import { ComponentProps, KeyboardEvent, useContext, useEffect, useRef, useState } from "react";
import {
  type CalendarDate,
  endOfMonth,
  endOfYear,
  getLocalTimeZone,
  isSameMonth,
  isSameYear,
  startOfMonth,
  startOfYear,
  today,
} from "@internationalized/date";
import { useDateFormatter, useLocale } from "@react-aria/i18n";
import { useTranslation } from "react-i18next";
import { Icons } from "./icons";
import {
  Button,
  CalendarCell as CalendarCellRac,
  CalendarGridBody as CalendarGridBodyRac,
  CalendarGridHeader as CalendarGridHeaderRac,
  CalendarGrid as CalendarGridRac,
  CalendarHeaderCell as CalendarHeaderCellRac,
  Calendar as CalendarRac,
  CalendarStateContext,
  composeRenderProps,
  Heading as HeadingRac,
  RangeCalendar as RangeCalendarRac,
  type CalendarProps as CalendarRacProps,
  type DateValue,
} from "react-aria-components";

import { cn } from "../../lib/utils";

interface BaseCalendarProps {
  className?: string;
  /** "large" fills its container with full-size touch targets, for phone screens. */
  size?: "default" | "large";
}

// Single-date selection; ComponentProps of the generic Calendar widens onChange to every selection mode.
type CalendarProps = CalendarRacProps<DateValue> &
  BaseCalendarProps & {
    /**
     * Shown beside a field that is being typed in: the calendar takes no focus
     * on open or navigation, so typing carries on; picking a day still selects.
     */
    keepFieldFocus?: boolean;
  };
type RangeCalendarProps = ComponentProps<typeof RangeCalendarRac> & BaseCalendarProps;

type CalendarView = "day" | "month" | "year";

function navButtonClassName(large: boolean) {
  return cn(
    "text-muted-foreground/80 hover:bg-accent hover:text-foreground focus-visible:outline-ring flex size-9 items-center justify-center rounded-md transition-[color,box-shadow] outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid disabled:pointer-events-none disabled:opacity-30",
    large && "size-11 rounded-full",
  );
}

function CalendarHeader({ large = false }: { large?: boolean }) {
  const { t } = useTranslation();
  const navButton = navButtonClassName(large);
  return (
    <header className={cn("flex w-full items-center gap-1 pb-1", large && "pb-3")}>
      <Button slot="previous" aria-label={t("ui:datePicker.previousMonth", "Previous month")} className={navButton}>
        <Icons.ChevronLeft size={16} className="rtl:rotate-180" />
      </Button>
      <HeadingRac className={cn("grow text-center text-sm font-medium", large && "text-base font-semibold")} />
      <Button slot="next" aria-label={t("ui:datePicker.nextMonth", "Next month")} className={navButton}>
        <Icons.ChevronRight size={16} className="rtl:rotate-180" />
      </Button>
    </header>
  );
}

/** Whether no day from `start` to `end` falls within the calendar's bounds. */
function isOutOfBounds(start: CalendarDate, end: CalendarDate, min?: DateValue | null, max?: DateValue | null) {
  return (min != null && end.compare(min) < 0) || (max != null && start.compare(max) > 0);
}

/** The selected date; this calendar selects a single one. */
function selectedDate(value: CalendarDate | readonly (CalendarDate | null)[] | null) {
  return value != null && !("length" in value) ? value : null;
}

/** First year of the decade around `date`, keeping its month and day. */
function decadeStart(date: CalendarDate) {
  return date.subtract({ years: date.year % 10 });
}

/**
 * Header of the single-date calendar: the title steps up a level (days, then
 * months, then years) and the arrows move by the level shown.
 */
function CalendarViewHeader({
  view,
  onViewChange,
  large,
  keepFieldFocus,
}: {
  view: CalendarView;
  onViewChange: (view: CalendarView) => void;
  large: boolean;
  keepFieldFocus: boolean;
}) {
  const { t } = useTranslation();
  const state = useContext(CalendarStateContext);
  const calendar = state?.focusedDate.calendar.identifier;
  const timeZone = state?.timeZone ?? getLocalTimeZone();
  const monthYearFormatter = useDateFormatter({ month: "long", year: "numeric", calendar, timeZone });
  const yearFormatter = useDateFormatter({ year: "numeric", calendar, timeZone });
  if (!state) return null;

  const navButton = navButtonClassName(large);
  const titleClassName = cn("grow text-center text-sm font-medium", large && "text-base font-semibold");
  const focused = state.focusedDate;
  const decade = decadeStart(focused);
  const decadeEnd = endOfYear(decade.add({ years: 9 }));

  let title: string;
  if (view === "day") {
    title = monthYearFormatter.format(state.visibleRange.start.toDate(timeZone));
  } else if (view === "month") {
    title = yearFormatter.format(focused.toDate(timeZone));
  } else {
    title = yearFormatter.formatRange(startOfYear(decade).toDate(timeZone), decadeEnd.toDate(timeZone));
  }

  const step = view === "month" ? 1 : 10;
  const previousStart =
    view === "month" ? startOfYear(focused.subtract({ years: 1 })) : startOfYear(decade.subtract({ years: 10 }));
  const previousEnd = view === "month" ? endOfYear(previousStart) : endOfYear(decade.subtract({ years: 1 }));
  const nextStart = view === "month" ? startOfYear(focused.add({ years: 1 })) : startOfYear(decade.add({ years: 10 }));
  const nextEnd = view === "month" ? endOfYear(nextStart) : endOfYear(decade.add({ years: 19 }));
  const previousDisabled =
    state.isDisabled || isOutOfBounds(previousStart, previousEnd, state.minValue, state.maxValue);
  const nextDisabled = state.isDisabled || isOutOfBounds(nextStart, nextEnd, state.minValue, state.maxValue);

  return (
    <header className={cn("flex w-full items-center gap-1 pb-1", large && "pb-3")}>
      {view === "day" ? (
        <Button
          slot="previous"
          preventFocusOnPress={keepFieldFocus}
          aria-label={t("ui:datePicker.previousMonth", "Previous month")}
          className={navButton}
        >
          <Icons.ChevronLeft size={16} className="rtl:rotate-180" />
        </Button>
      ) : (
        <button
          type="button"
          className={navButton}
          disabled={previousDisabled}
          onClick={() => state.setFocusedDate(focused.subtract({ years: step }))}
          aria-label={
            view === "month"
              ? t("ui:datePicker.previousYear", "Previous year")
              : t("ui:datePicker.previousDecade", "Previous decade")
          }
        >
          <Icons.ChevronLeft size={16} className="rtl:rotate-180" />
        </button>
      )}
      {view === "year" ? (
        <span className={titleClassName} aria-live="polite">
          {title}
        </span>
      ) : (
        <button
          type="button"
          disabled={state.isDisabled}
          onClick={() => onViewChange(view === "day" ? "month" : "year")}
          className={cn(
            titleClassName,
            "hover:bg-accent focus-visible:outline-ring flex h-9 items-center justify-center gap-1 rounded-md outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid",
            large && "h-11",
          )}
        >
          <span aria-live={view === "month" ? "polite" : undefined}>{title}</span>
          <Icons.ChevronDown size={14} className="text-muted-foreground" aria-hidden="true" />
          <span className="sr-only">
            {view === "day"
              ? t("ui:datePicker.chooseMonth", "Choose month")
              : t("ui:datePicker.chooseYear", "Choose year")}
          </span>
        </button>
      )}
      {view === "day" ? (
        <Button
          slot="next"
          preventFocusOnPress={keepFieldFocus}
          aria-label={t("ui:datePicker.nextMonth", "Next month")}
          className={navButton}
        >
          <Icons.ChevronRight size={16} className="rtl:rotate-180" />
        </Button>
      ) : (
        <button
          type="button"
          className={navButton}
          disabled={nextDisabled}
          onClick={() => state.setFocusedDate(focused.add({ years: step }))}
          aria-label={
            view === "month" ? t("ui:datePicker.nextYear", "Next year") : t("ui:datePicker.nextDecade", "Next decade")
          }
        >
          <Icons.ChevronRight size={16} className="rtl:rotate-180" />
        </button>
      )}
    </header>
  );
}

interface PeriodCell {
  date: CalendarDate;
  label: string;
  accessibleLabel: string;
  isSelected: boolean;
  isCurrent: boolean;
  isOutside: boolean;
  isDisabled: boolean;
  /** The cell Tab lands on and that takes focus when the view opens. */
  isFocusTarget: boolean;
}

/** A 3-column grid of months or years; arrow keys move between cells. */
function PeriodGrid({
  cells,
  label,
  large,
  keepFieldFocus,
  onPick,
}: {
  cells: PeriodCell[];
  label: string;
  large: boolean;
  keepFieldFocus: boolean;
  onPick: (date: CalendarDate) => void;
}) {
  const { direction } = useLocale();
  const ref = useRef<HTMLDivElement>(null);
  const columns = 3;

  // The grid only appears after a click or key on the calendar; focus follows
  // it so keyboard users stay in place and Escape still reaches the calendar.
  useEffect(() => {
    if (keepFieldFocus) return;
    ref.current?.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.focus();
  }, [keepFieldFocus]);

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const forward = direction === "rtl" ? -1 : 1;
    const steps: Record<string, number> = {
      ArrowLeft: -forward,
      ArrowRight: forward,
      ArrowUp: -columns,
      ArrowDown: columns,
    };
    const delta = steps[event.key];
    if (!delta) return;
    const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
    let index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (index < 0) return;
    event.preventDefault();
    do {
      index += delta;
    } while (buttons[index]?.disabled);
    buttons[index]?.focus();
  };

  return (
    <div
      ref={ref}
      role="group"
      aria-label={label}
      onKeyDown={handleKeyDown}
      className={cn("grid w-63 grid-cols-3 gap-1", large && "w-full")}
    >
      {cells.map((cell) => (
        <button
          key={cell.date.toString()}
          type="button"
          tabIndex={cell.isFocusTarget ? 0 : -1}
          disabled={cell.isDisabled}
          aria-label={cell.accessibleLabel}
          aria-pressed={cell.isSelected}
          onClick={() => onPick(cell.date)}
          className={cn(
            "hover:bg-accent hover:text-foreground focus-visible:outline-ring relative flex h-14 items-center justify-center rounded-md text-sm font-normal whitespace-nowrap outline-none transition-colors duration-150 focus-visible:z-10 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-solid disabled:pointer-events-none disabled:opacity-30",
            large && "text-base",
            cell.isOutside ? "text-secondary" : "text-foreground",
            cell.isSelected && "bg-primary text-primary-foreground hover:bg-primary hover:text-primary-foreground",
            cell.isCurrent &&
              cn(
                "after:bg-primary after:pointer-events-none after:absolute after:bottom-2 after:left-1/2 after:z-10 after:size-[3px] after:-translate-x-1/2 after:rounded-full",
                cell.isSelected && "after:bg-background",
              ),
          )}
        >
          {cell.label}
        </button>
      ))}
    </div>
  );
}

interface PeriodViewProps {
  large: boolean;
  keepFieldFocus: boolean;
  onPick: () => void;
}

function MonthView({ large, keepFieldFocus, onPick }: PeriodViewProps) {
  const state = useContext(CalendarStateContext);
  const calendar = state?.focusedDate.calendar.identifier;
  const timeZone = state?.timeZone ?? getLocalTimeZone();
  const shortFormatter = useDateFormatter({ month: "short", calendar, timeZone });
  const longFormatter = useDateFormatter({ month: "long", year: "numeric", calendar, timeZone });
  const yearFormatter = useDateFormatter({ year: "numeric", calendar, timeZone });
  if (!state) return null;

  const focused = state.focusedDate;
  const selected = selectedDate(state.value);
  const current = today(timeZone);
  const cells = Array.from({ length: focused.calendar.getMonthsInYear(focused) }, (_, index): PeriodCell => {
    const date = focused.set({ month: index + 1 });
    // Calendars like the 4-5-4 fiscal one name each month after a Gregorian month.
    const display = (date.calendar.getFormattableMonth?.(date) ?? date).toDate(timeZone);
    return {
      date,
      label: shortFormatter.format(display),
      accessibleLabel: longFormatter.format(display),
      isSelected: selected != null && isSameMonth(selected, date),
      isCurrent: isSameMonth(current, date),
      isOutside: false,
      isDisabled:
        state.isDisabled || isOutOfBounds(startOfMonth(date), endOfMonth(date), state.minValue, state.maxValue),
      isFocusTarget: date.month === focused.month,
    };
  });

  return (
    <PeriodGrid
      cells={cells}
      label={yearFormatter.format(focused.toDate(timeZone))}
      large={large}
      keepFieldFocus={keepFieldFocus}
      onPick={(date) => {
        state.setFocusedDate(date);
        onPick();
      }}
    />
  );
}

function YearView({ large, keepFieldFocus, onPick }: PeriodViewProps) {
  const state = useContext(CalendarStateContext);
  const calendar = state?.focusedDate.calendar.identifier;
  const timeZone = state?.timeZone ?? getLocalTimeZone();
  const yearFormatter = useDateFormatter({ year: "numeric", calendar, timeZone });
  if (!state) return null;

  const focused = state.focusedDate;
  const decade = decadeStart(focused);
  const selected = selectedDate(state.value);
  const current = today(timeZone);
  // The decade plus the year either side, greyed like the days outside a month.
  const cells = Array.from({ length: 12 }, (_, index): PeriodCell => {
    const date = decade.add({ years: index - 1 });
    const label = yearFormatter.format(date.toDate(timeZone));
    return {
      date,
      label,
      accessibleLabel: label,
      isSelected: selected != null && isSameYear(selected, date),
      isCurrent: isSameYear(current, date),
      isOutside: index === 0 || index === 11,
      isDisabled: state.isDisabled || isOutOfBounds(startOfYear(date), endOfYear(date), state.minValue, state.maxValue),
      isFocusTarget: isSameYear(focused, date),
    };
  });

  return (
    <PeriodGrid
      cells={cells}
      label={yearFormatter.formatRange(
        startOfYear(decade).toDate(timeZone),
        endOfYear(decade.add({ years: 9 })).toDate(timeZone),
      )}
      large={large}
      keepFieldFocus={keepFieldFocus}
      onPick={(date) => {
        state.setFocusedDate(date);
        onPick();
      }}
    />
  );
}

/**
 * Days, months or years of the single-date calendar. Picking a year shows its
 * months and picking a month shows its days; only a day selects a date.
 */
function CalendarViews({ large, keepFieldFocus }: { large: boolean; keepFieldFocus: boolean }) {
  const state = useContext(CalendarStateContext);
  const [view, setView] = useState<CalendarView>("day");

  const showDays = () => {
    setView("day");
    // Puts focus back on the focused day, as the cell that had it is gone.
    if (!keepFieldFocus) state?.setFocused(true);
  };

  // Escape goes back to the days rather than closing the popover or sheet.
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (view === "day" || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    showDays();
  };

  return (
    <div className="contents" onKeyDown={handleKeyDown}>
      <CalendarViewHeader view={view} onViewChange={setView} large={large} keepFieldFocus={keepFieldFocus} />
      {view === "day" && <CalendarGridComponent large={large} />}
      {view === "month" && <MonthView large={large} keepFieldFocus={keepFieldFocus} onPick={showDays} />}
      {view === "year" && <YearView large={large} keepFieldFocus={keepFieldFocus} onPick={() => setView("month")} />}
    </div>
  );
}

function CalendarGridComponent({ isRange = false, large = false }: { isRange?: boolean; large?: boolean }) {
  const now = today(getLocalTimeZone());
  // Up to 44px, and narrower when seven columns don't fit (a 320px screen leaves 288px).
  const largeCell = large && "mx-auto aspect-square size-auto w-full max-w-11 rounded-full text-base";

  return (
    <CalendarGridRac className={cn(large && "w-full")}>
      <CalendarGridHeaderRac>
        {(day) => (
          <CalendarHeaderCellRac
            className={cn("text-muted-foreground/80 size-9 rounded-md p-0 text-xs font-medium", large && "h-9 w-auto")}
          >
            {day}
          </CalendarHeaderCellRac>
        )}
      </CalendarGridHeaderRac>
      <CalendarGridBodyRac className={cn("[&_td]:px-0 [&_td]:py-px", large && "[&_td]:py-0.5")}>
        {(date) => (
          <CalendarCellRac date={date} className="group outline-none">
            {/* Checks if date is outside currently displaying month and grays out */}
            {({ isOutsideMonth, formattedDate }) =>
              isOutsideMonth ? (
                <div
                  className={cn(
                    "group-data-hovered:bg-accent group-data-selected:bg-primary group-data-hovered:text-foreground group-data-selected:text-primary-foreground group-data-focus-visible:outline-solid group-data-focus-visible:outline-2 group-data-focus-visible:-outline-offset-2 group-data-focus-visible:outline-ring text-secondary group-data-disabled:pointer-events-none group-data-disabled:opacity-30 group-data-focus-visible:z-10 group-data-unavailable:pointer-events-none group-data-unavailable:line-through group-data-unavailable:opacity-30 relative flex size-9 cursor-default items-center justify-center whitespace-nowrap rounded-md p-0 text-sm font-normal outline-none",
                    largeCell,
                  )}
                >
                  {formattedDate}
                </div>
              ) : (
                <div
                  className={cn(
                    "group-data-hovered:bg-accent group-data-selected:bg-primary group-data-hovered:text-foreground group-data-selected:text-primary-foreground group-data-focus-visible:outline-solid group-data-focus-visible:outline-2 group-data-focus-visible:-outline-offset-2 group-data-focus-visible:outline-ring text-foreground hover:bg-secondary group-data-disabled:pointer-events-none group-data-disabled:opacity-30 group-data-focus-visible:z-10 group-data-unavailable:pointer-events-none group-data-unavailable:line-through group-data-unavailable:opacity-30 relative flex size-9 items-center justify-center whitespace-nowrap rounded-md p-0 text-sm font-normal outline-none transition-colors duration-150",
                    largeCell,
                    isRange &&
                      "group-data-selected:bg-accent group-data-selected:text-foreground group-data-invalid:group-data-selection-end:bg-destructive group-data-invalid:group-data-selection-start:bg-destructive group-data-selection-end:bg-primary group-data-selection-start:bg-primary group-data-selection-end:text-primary-foreground group-data-selection-start:text-primary-foreground group-data-invalid:bg-destructive-subtle group-data-selected:rounded-none group-data-selection-end:rounded-e-md group-data-invalid:group-data-selection-end:text-white group-data-selection-start:rounded-s-md group-data-invalid:group-data-selection-start:text-white",
                    date.compare(now) === 0 &&
                      cn(
                        "after:bg-primary after:pointer-events-none after:absolute after:bottom-1 after:left-1/2 after:z-10 after:size-[3px] after:-translate-x-1/2 after:rounded-full",
                        isRange
                          ? "group-data-selection-end:after:bg-background group-data-selection-start:after:bg-background"
                          : "group-data-selected:after:bg-background",
                      ),
                  )}
                >
                  {formattedDate}
                </div>
              )
            }
          </CalendarCellRac>
        )}
      </CalendarGridBodyRac>
    </CalendarGridRac>
  );
}

function Calendar({ className, size = "default", keepFieldFocus = false, ...props }: CalendarProps) {
  const large = size === "large";
  return (
    <CalendarRac
      {...props}
      {...(keepFieldFocus && { autoFocus: false })}
      className={composeRenderProps(className, (className) => cn(large ? "w-full" : "w-fit", className))}
    >
      <CalendarViews large={large} keepFieldFocus={keepFieldFocus} />
    </CalendarRac>
  );
}

function RangeCalendar({ className, size: _size, ...props }: RangeCalendarProps) {
  return (
    <RangeCalendarRac {...props} className={composeRenderProps(className, (className) => cn("w-fit", className))}>
      <CalendarHeader />
      <CalendarGridComponent isRange />
    </RangeCalendarRac>
  );
}

export { Calendar, RangeCalendar };
