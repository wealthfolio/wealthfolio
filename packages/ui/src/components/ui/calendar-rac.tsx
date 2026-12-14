import {
  ComponentProps,
  createContext,
  KeyboardEvent,
  MouseEvent,
  PointerEvent,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  type CalendarDate,
  type DateFormatter,
  endOfMonth,
  endOfYear,
  getLocalTimeZone,
  GregorianCalendar,
  isSameDay,
  isSameMonth,
  isSameYear,
  startOfMonth,
  startOfYear,
  today,
} from "@internationalized/date";
import { useDateFormatter, useLocale } from "@react-aria/i18n";
import { useTranslation } from "react-i18next";
import { Icons } from "./icons";
// Per-component entry points: the react-aria-components index loads every component.
import { Button } from "react-aria-components/Button";
import {
  CalendarCell as CalendarCellRac,
  CalendarGridBody as CalendarGridBodyRac,
  CalendarGridHeader as CalendarGridHeaderRac,
  CalendarGrid as CalendarGridRac,
  CalendarHeaderCell as CalendarHeaderCellRac,
  Calendar as CalendarRac,
  CalendarStateContext,
  type CalendarProps as CalendarRacProps,
  type DateValue,
} from "react-aria-components/Calendar";
import { composeRenderProps } from "react-aria-components/composeRenderProps";
import { Heading as HeadingRac } from "react-aria-components/Heading";
import { RangeCalendar as RangeCalendarRac } from "react-aria-components/RangeCalendar";

import { cn } from "../../lib/utils";

interface BaseCalendarProps {
  className?: string;
  /** "large" fills its container with full-size touch targets, for phone screens. */
  size?: "default" | "large";
}

/**
 * Days shown as a range on the single-date calendar, for a range picked
 * across two fields; either end may be missing.
 */
interface CalendarRangeHighlight {
  start: CalendarDate | null;
  end: CalendarDate | null;
  /** The day under the pointer, or null once it leaves the days. */
  onHoverChange?: (date: CalendarDate | null) => void;
}

const RangeHighlightContext = createContext<CalendarRangeHighlight | null>(null);

// Single-date selection; ComponentProps of the generic Calendar widens onChange to every selection mode.
type CalendarProps = CalendarRacProps<DateValue> &
  BaseCalendarProps & {
    /**
     * Shown beside a field that is being typed in: the calendar takes no focus
     * on open or navigation, so typing carries on; picking a day still selects.
     */
    keepFieldFocus?: boolean;
    rangeHighlight?: CalendarRangeHighlight;
    /**
     * The level that selects: "month" or "year" opens on that grid and picks a
     * whole month or year, reported by `onPickPeriod` with its first day; the
     * title still climbs to the levels above.
     */
    pickLevel?: PickLevel;
    onPickPeriod?: (start: CalendarDate) => void;
    /** Months shown side by side over the days; the levels above take their width. */
    visibleMonths?: 1 | 2;
    /** Give the day header separate controls for browsing months and years. */
    directMonthYearJumps?: boolean;
  };
type PickLevel = "day" | "month" | "year";
type RangeCalendarProps = ComponentProps<typeof RangeCalendarRac> & BaseCalendarProps;

type CalendarView = "day" | "month" | "year" | "decade";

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

/** First year of the century around `date`, keeping its month and day. */
function centuryStart(date: CalendarDate) {
  return date.subtract({ years: date.year % 100 });
}

/** "2010–2019": two years, tight enough to fit a grid cell. */
function yearSpan(formatter: DateFormatter, first: CalendarDate, last: CalendarDate, timeZone: string) {
  return `${formatter.format(first.toDate(timeZone))}–${formatter.format(last.toDate(timeZone))}`;
}

/**
 * Header of the single-date calendar: the title steps up a level (days, then
 * months, years and decades) and the arrows move by the level shown.
 */
function CalendarViewHeader({
  view,
  onViewChange,
  large,
  keepFieldFocus,
  monthOffset = 0,
  side = "both",
  directMonthYearJumps = false,
}: {
  view: CalendarView;
  onViewChange: (view: CalendarView) => void;
  large: boolean;
  keepFieldFocus: boolean;
  /** Over the days, which visible month the title names. */
  monthOffset?: number;
  directMonthYearJumps?: boolean;
  /** Over the first of two months, only the previous arrow; over the second, only the next. */
  side?: "both" | "start" | "end";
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
  const century = centuryStart(focused);

  const visibleMonth = state.visibleRange.start.add({ months: monthOffset });
  const titles: Record<CalendarView, string> = {
    day: monthYearFormatter.format(visibleMonth.toDate(timeZone)),
    month: yearFormatter.format(focused.toDate(timeZone)),
    year: yearSpan(yearFormatter, decade, decade.add({ years: 9 }), timeZone),
    // The first year of its first and last decades, as its cells show them.
    decade: yearSpan(yearFormatter, century, century.add({ years: 90 }), timeZone),
  };
  const levelUp: Partial<Record<CalendarView, { view: CalendarView; label: string }>> = {
    day: { view: "month", label: t("ui:datePicker.chooseMonth", "Choose month") },
    month: { view: "year", label: t("ui:datePicker.chooseYear", "Choose year") },
    year: { view: "decade", label: t("ui:datePicker.chooseDecade", "Choose decade") },
  };
  const arrows: Record<Exclude<CalendarView, "day">, { years: number; previous: string; next: string }> = {
    month: {
      years: 1,
      previous: t("ui:datePicker.previousYear", "Previous year"),
      next: t("ui:datePicker.nextYear", "Next year"),
    },
    year: {
      years: 10,
      previous: t("ui:datePicker.previousDecade", "Previous decade"),
      next: t("ui:datePicker.nextDecade", "Next decade"),
    },
    decade: {
      years: 100,
      previous: t("ui:datePicker.previousCentury", "Previous century"),
      next: t("ui:datePicker.nextCentury", "Next century"),
    },
  };

  const title = titles[view];
  const up = levelUp[view];
  const arrow = view === "day" ? null : arrows[view];
  const periodStart = view === "decade" ? century : view === "year" ? decade : startOfYear(focused);
  const span = arrow?.years ?? 1;
  const previousDisabled =
    state.isDisabled ||
    isOutOfBounds(
      startOfYear(periodStart.subtract({ years: span })),
      endOfYear(periodStart.subtract({ years: 1 })),
      state.minValue,
      state.maxValue,
    );
  const nextDisabled =
    state.isDisabled ||
    isOutOfBounds(
      startOfYear(periodStart.add({ years: span })),
      endOfYear(periodStart.add({ years: 2 * span - 1 })),
      state.minValue,
      state.maxValue,
    );

  const spacer = (
    <span className={cn("h-9 w-[var(--calendar-day-size,2.25rem)] shrink-0", large && "size-11")} aria-hidden="true" />
  );
  const jumpTo = (level: CalendarView) => {
    if (view === "day") state.setFocusedDate(visibleMonth);
    onViewChange(level);
  };
  const directJumps = view === "day" && directMonthYearJumps;
  const jumpClassName = cn(
    "hover:bg-accent focus-visible:outline-ring inline-flex min-h-9 items-center gap-0.5 rounded-md px-1 outline-none focus-visible:outline-2 focus-visible:outline-solid",
    large && "min-h-11",
  );
  const jumpLabels = {
    month: t("ui:datePicker.chooseMonth", "Choose month"),
    year: t("ui:datePicker.chooseYear", "Choose year"),
  };

  return (
    <header className={cn("flex w-full items-center gap-1 pb-1", large && "pb-3")}>
      {side === "end" ? (
        spacer
      ) : arrow ? (
        <button
          type="button"
          className={navButton}
          disabled={previousDisabled}
          onClick={() => state.setFocusedDate(focused.subtract({ years: span }))}
          aria-label={arrow.previous}
        >
          <Icons.ChevronLeft size={16} className="rtl:rotate-180" />
        </button>
      ) : (
        <Button
          slot="previous"
          preventFocusOnPress={keepFieldFocus}
          aria-label={t("ui:datePicker.previousMonth", "Previous month")}
          className={navButton}
        >
          <Icons.ChevronLeft size={16} className="rtl:rotate-180" />
        </Button>
      )}
      {directJumps ? (
        <div className={cn(titleClassName, "flex min-w-0 items-center justify-center whitespace-pre")}>
          {monthYearFormatter.formatToParts(visibleMonth.toDate(timeZone)).map((part, index) => {
            const level = part.type === "month" ? "month" : ["year", "relatedYear"].includes(part.type) ? "year" : null;
            return level ? (
              <button
                key={index}
                type="button"
                disabled={state.isDisabled}
                aria-label={`${title} ${jumpLabels[level]}`}
                onClick={() => jumpTo(level)}
                className={cn(jumpClassName, level === "month" ? "min-w-0" : "shrink-0")}
              >
                <span
                  className={
                    level === "month" ? "min-w-0 text-center leading-tight wrap-anywhere whitespace-normal" : undefined
                  }
                >
                  {part.value}
                </span>
                <Icons.ChevronDown size={12} className="text-muted-foreground shrink-0" aria-hidden="true" />
              </button>
            ) : (
              <span key={index}>{part.value}</span>
            );
          })}
        </div>
      ) : up ? (
        <button
          type="button"
          disabled={state.isDisabled}
          onClick={() => jumpTo(up.view)}
          className={cn(
            titleClassName,
            "hover:bg-accent focus-visible:outline-ring flex h-9 min-w-0 items-center justify-center gap-1 rounded-md outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid",
            large && "h-11",
          )}
        >
          <span className="truncate" aria-live={view === "day" ? undefined : "polite"}>
            {title}
          </span>
          <Icons.ChevronDown size={14} className="text-muted-foreground shrink-0" aria-hidden="true" />
          <span className="sr-only">{up.label}</span>
        </button>
      ) : (
        <span className={titleClassName} aria-live="polite">
          {title}
        </span>
      )}
      {side === "start" ? (
        spacer
      ) : arrow ? (
        <button
          type="button"
          className={navButton}
          disabled={nextDisabled}
          onClick={() => state.setFocusedDate(focused.add({ years: span }))}
          aria-label={arrow.next}
        >
          <Icons.ChevronRight size={16} className="rtl:rotate-180" />
        </button>
      ) : (
        <Button
          slot="next"
          preventFocusOnPress={keepFieldFocus}
          aria-label={t("ui:datePicker.nextMonth", "Next month")}
          className={navButton}
        >
          <Icons.ChevronRight size={16} className="rtl:rotate-180" />
        </Button>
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

/** A 3-column grid of months, years or decades; arrow keys move between cells. */
function PeriodGrid({
  cells,
  label,
  large,
  fill,
  keepFieldFocus,
  onPick,
}: {
  cells: PeriodCell[];
  label: string;
  large: boolean;
  fill: boolean;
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
      className={cn("grid w-63 grid-cols-3 gap-1", (large || fill) && "w-full")}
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
  /** Takes the width of the calendar, as when it shows two months. */
  fill: boolean;
  keepFieldFocus: boolean;
  onPick: (date: CalendarDate) => void;
}

function MonthView({ large, fill, keepFieldFocus, onPick }: PeriodViewProps) {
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
      fill={fill}
      keepFieldFocus={keepFieldFocus}
      onPick={(date) => {
        state.setFocusedDate(date);
        onPick(date);
      }}
    />
  );
}

function YearView({ large, fill, keepFieldFocus, onPick }: PeriodViewProps) {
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
      label={yearSpan(yearFormatter, decade, decade.add({ years: 9 }), timeZone)}
      large={large}
      fill={fill}
      keepFieldFocus={keepFieldFocus}
      onPick={(date) => {
        state.setFocusedDate(date);
        onPick(date);
      }}
    />
  );
}

function DecadeView({ large, fill, keepFieldFocus, onPick }: PeriodViewProps) {
  const state = useContext(CalendarStateContext);
  const calendar = state?.focusedDate.calendar.identifier;
  const timeZone = state?.timeZone ?? getLocalTimeZone();
  const yearFormatter = useDateFormatter({ year: "numeric", calendar, timeZone });
  if (!state) return null;

  const focused = state.focusedDate;
  const century = centuryStart(focused);
  const selected = selectedDate(state.value);
  const current = today(timeZone);
  const within = (date: CalendarDate, start: CalendarDate) => date.year >= start.year && date.year <= start.year + 9;
  // The century plus the decade either side, greyed like the years outside a decade.
  const cells = Array.from({ length: 12 }, (_, index): PeriodCell => {
    const date = century.add({ years: (index - 1) * 10 });
    return {
      date,
      // Each decade by its first year, as the years are by theirs.
      label: yearFormatter.format(date.toDate(timeZone)),
      accessibleLabel: yearSpan(yearFormatter, date, date.add({ years: 9 }), timeZone),
      isSelected: selected != null && within(selected, date),
      isCurrent: within(current, date),
      isOutside: index === 0 || index === 11,
      isDisabled:
        state.isDisabled ||
        isOutOfBounds(startOfYear(date), endOfYear(date.add({ years: 9 })), state.minValue, state.maxValue),
      isFocusTarget: within(focused, date),
    };
  });

  return (
    <PeriodGrid
      cells={cells}
      label={yearSpan(yearFormatter, century, century.add({ years: 90 }), timeZone)}
      large={large}
      fill={fill}
      keepFieldFocus={keepFieldFocus}
      onPick={(date) => {
        state.setFocusedDate(date);
        onPick(date);
      }}
    />
  );
}

/**
 * Days, months, years or decades of the single-date calendar. Picking a
 * decade shows its years, a year its months and a month its days; only a day
 * selects a date, unless `pickLevel` makes months or years select.
 */
function CalendarViews({
  large,
  keepFieldFocus,
  pickLevel,
  onPickPeriod,
  visibleMonths,
  directMonthYearJumps,
}: {
  large: boolean;
  keepFieldFocus: boolean;
  pickLevel: PickLevel;
  onPickPeriod?: (start: CalendarDate) => void;
  visibleMonths: 1 | 2;
  directMonthYearJumps: boolean;
}) {
  const state = useContext(CalendarStateContext);
  const [view, setView] = useState<CalendarView>(pickLevel);
  const [focusDrillDown, setFocusDrillDown] = useState(false);

  const changeViewFromHeading = (next: CalendarView) => {
    if (directMonthYearJumps || (keepFieldFocus && pickLevel !== "day")) {
      setFocusDrillDown(document.activeElement?.tagName !== "INPUT");
    }
    setView(next);
  };

  const showBase = () => {
    setView(pickLevel);
    // Puts focus back on the focused day, as the cell that had it is gone.
    if (pickLevel === "day" && (!keepFieldFocus || focusDrillDown)) state?.setFocused(true);
  };

  // Escape goes back to the level that selects rather than closing the popover or sheet.
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (view === pickLevel || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    showBase();
  };

  const fill = visibleMonths === 2;
  if (view === "day" && fill) {
    return (
      <div
        className="grid grid-cols-[repeat(2,calc(7*var(--calendar-day-size,2.25rem)))] gap-[var(--calendar-month-gap,1rem)]"
        onKeyDown={handleKeyDown}
      >
        {([0, 1] as const).map((offset) => (
          <div key={offset} className="flex min-w-0 flex-col">
            <CalendarViewHeader
              view="day"
              onViewChange={changeViewFromHeading}
              directMonthYearJumps={directMonthYearJumps}
              large={large}
              keepFieldFocus={keepFieldFocus}
              monthOffset={offset}
              side={offset === 0 ? "start" : "end"}
            />
            <CalendarGridComponent large={large} keepFieldFocus={keepFieldFocus} offset={offset} hideOutsideDays />
          </div>
        ))}
      </div>
    );
  }

  const keepFocusInField = keepFieldFocus && !focusDrillDown;

  return (
    <div
      className={fill ? "w-[calc(14*var(--calendar-day-size,2.25rem)_+_var(--calendar-month-gap,1rem))]" : "contents"}
      onKeyDown={handleKeyDown}
    >
      <CalendarViewHeader
        view={view}
        onViewChange={changeViewFromHeading}
        large={large}
        keepFieldFocus={keepFieldFocus}
        directMonthYearJumps={directMonthYearJumps}
      />
      {view === "day" && <CalendarGridComponent large={large} keepFieldFocus={keepFieldFocus} />}
      {view === "month" && (
        <MonthView
          large={large}
          fill={fill}
          keepFieldFocus={keepFocusInField}
          onPick={(date) => (pickLevel === "month" ? onPickPeriod?.(startOfMonth(date)) : showBase())}
        />
      )}
      {view === "year" && (
        <YearView
          large={large}
          fill={fill}
          keepFieldFocus={keepFocusInField}
          onPick={(date) => (pickLevel === "year" ? onPickPeriod?.(startOfYear(date)) : setView("month"))}
        />
      )}
      {view === "decade" && (
        <DecadeView large={large} fill={fill} keepFieldFocus={keepFocusInField} onPick={() => setView("year")} />
      )}
    </div>
  );
}

/** Where `date` falls in a highlighted range, if one is shown. */
function highlightOf(date: CalendarDate, highlight: CalendarRangeHighlight | null) {
  const { start = null, end = null } = highlight ?? {};
  const isStart = start != null && isSameDay(date, start);
  const isEnd = end != null && isSameDay(date, end);
  const isWithin = start != null && end != null && date.compare(start) > 0 && date.compare(end) < 0;
  return { isStart, isEnd, isWithin, isEdge: isStart || isEnd, isAlone: (isStart && !end) || (isEnd && !start) };
}

function rangeHighlightClassName({ isStart, isEnd, isWithin, isEdge, isAlone }: ReturnType<typeof highlightOf>) {
  return cn(
    isWithin && "bg-accent text-foreground rounded-none",
    isEdge &&
      "bg-primary text-primary-foreground hover:bg-primary group-data-hovered:bg-primary group-data-hovered:text-primary-foreground rounded-none",
    isStart && "rounded-s-md",
    isEnd && "rounded-e-md",
    isAlone && "rounded-md",
  );
}

function CalendarGridComponent({
  isRange = false,
  large = false,
  keepFieldFocus = false,
  offset = 0,
  hideOutsideDays = false,
}: {
  isRange?: boolean;
  large?: boolean;
  keepFieldFocus?: boolean;
  /** Which visible month this grid shows, when there are several. */
  offset?: number;
  /** Leaves the days of the months around blank, as the month beside shows them. */
  hideOutsideDays?: boolean;
}) {
  const now = today(getLocalTimeZone());
  const highlight = useContext(RangeHighlightContext);
  const state = useContext(CalendarStateContext);
  // Up to 44px, and narrower when seven columns don't fit (a 320px screen leaves 288px).
  const largeCell = large && "mx-auto aspect-square size-auto w-full max-w-11 rounded-full text-base";
  const daySize = "size-[var(--calendar-day-size,2.25rem)]";

  return (
    <CalendarGridRac className={cn(large && "w-full")} offset={offset ? { months: offset } : undefined}>
      <CalendarGridHeaderRac>
        {(day) => (
          <CalendarHeaderCellRac
            className={cn(
              "text-muted-foreground/80 rounded-md p-0 text-xs font-medium",
              daySize,
              large && "h-9 w-auto",
            )}
          >
            {day}
          </CalendarHeaderCellRac>
        )}
      </CalendarGridHeaderRac>
      <CalendarGridBodyRac className={cn("[&_td]:px-0 [&_td]:py-px", large && "[&_td]:py-0.5")}>
        {(date) =>
          hideOutsideDays && state && !isSameMonth(date, state.visibleRange.start.add({ months: offset })) ? (
            <td aria-hidden="true" />
          ) : (
            <CalendarCellRac
              date={date}
              className="group outline-none"
              onHoverStart={() => highlight?.onHoverChange?.(date)}
              onHoverEnd={() => highlight?.onHoverChange?.(null)}
              // A pressed day takes the focus, which would leave the field;
              // beside a field a click selects it instead.
              {...(keepFieldFocus && {
                onPointerDownCapture: (event: PointerEvent<HTMLDivElement>) => event.stopPropagation(),
                onMouseDownCapture: (event: MouseEvent<HTMLDivElement>) => {
                  event.preventDefault();
                  event.stopPropagation();
                },
                onClick: () => {
                  if (state && !state.isCellDisabled(date) && !state.isCellUnavailable(date)) state.selectDate(date);
                },
              })}
            >
              {/* Checks if date is outside currently displaying month and grays out */}
              {({ isOutsideMonth, formattedDate }) =>
                isOutsideMonth ? (
                  <div
                    className={cn(
                      "group-data-hovered:bg-accent group-data-selected:bg-primary group-data-hovered:text-foreground group-data-selected:text-primary-foreground group-data-focus-visible:outline-solid group-data-focus-visible:outline-2 group-data-focus-visible:-outline-offset-2 group-data-focus-visible:outline-ring text-secondary group-data-disabled:pointer-events-none group-data-disabled:opacity-30 group-data-focus-visible:z-10 group-data-unavailable:pointer-events-none group-data-unavailable:line-through group-data-unavailable:opacity-30 relative flex cursor-default items-center justify-center whitespace-nowrap rounded-md p-0 text-sm font-normal outline-none",
                      daySize,
                      largeCell,
                    )}
                  >
                    {formattedDate}
                  </div>
                ) : (
                  <div
                    className={cn(
                      "group-data-hovered:bg-accent group-data-selected:bg-primary group-data-hovered:text-foreground group-data-selected:text-primary-foreground group-data-focus-visible:outline-solid group-data-focus-visible:outline-2 group-data-focus-visible:-outline-offset-2 group-data-focus-visible:outline-ring text-foreground hover:bg-secondary group-data-disabled:pointer-events-none group-data-disabled:opacity-30 group-data-focus-visible:z-10 group-data-unavailable:pointer-events-none group-data-unavailable:line-through group-data-unavailable:opacity-30 relative flex items-center justify-center whitespace-nowrap rounded-md p-0 text-sm font-normal outline-none transition-colors duration-150",
                      daySize,
                      largeCell,
                      isRange &&
                        "group-data-selected:bg-accent group-data-selected:text-foreground group-data-invalid:group-data-selection-end:bg-destructive group-data-invalid:group-data-selection-start:bg-destructive group-data-selection-end:bg-primary group-data-selection-start:bg-primary group-data-selection-end:text-primary-foreground group-data-selection-start:text-primary-foreground group-data-invalid:bg-destructive-subtle group-data-selected:rounded-none group-data-selection-end:rounded-e-md group-data-invalid:group-data-selection-end:text-white group-data-selection-start:rounded-s-md group-data-invalid:group-data-selection-start:text-white",
                      date.compare(now) === 0 &&
                        cn(
                          "after:bg-primary after:pointer-events-none after:absolute after:bottom-1 after:left-1/2 after:z-10 after:size-[3px] after:-translate-x-1/2 after:rounded-full",
                          isRange
                            ? "group-data-selection-end:after:bg-background group-data-selection-start:after:bg-background"
                            : "group-data-selected:after:bg-background",
                          highlightOf(date, highlight).isEdge && "after:bg-background",
                        ),
                      rangeHighlightClassName(highlightOf(date, highlight)),
                    )}
                  >
                    {formattedDate}
                  </div>
                )
              }
            </CalendarCellRac>
          )
        }
      </CalendarGridBodyRac>
    </CalendarGridRac>
  );
}

function Calendar({
  className,
  size = "default",
  keepFieldFocus = false,
  rangeHighlight = undefined,
  pickLevel = "day",
  onPickPeriod,
  visibleMonths = 1,
  directMonthYearJumps = false,
  ...props
}: CalendarProps) {
  const large = size === "large";
  return (
    <CalendarRac
      {...props}
      {...(visibleMonths === 2 && { visibleDuration: { months: 2 }, pageBehavior: "single" as const })}
      {...(keepFieldFocus && { autoFocus: false })}
      // A picked month or year is a Gregorian one, whatever calendar the locale uses.
      {...(pickLevel !== "day" && !props.createCalendar && { createCalendar: () => new GregorianCalendar() })}
      className={composeRenderProps(className, (className) => cn(large ? "w-full" : "w-fit", className))}
    >
      <RangeHighlightContext.Provider value={rangeHighlight ?? null}>
        <CalendarViews
          large={large}
          keepFieldFocus={keepFieldFocus}
          pickLevel={pickLevel}
          onPickPeriod={onPickPeriod}
          visibleMonths={visibleMonths}
          directMonthYearJumps={directMonthYearJumps}
        />
      </RangeHighlightContext.Provider>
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
export type { CalendarRangeHighlight };
