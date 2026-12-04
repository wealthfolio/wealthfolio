import { CalendarDate, endOfMonth } from "@internationalized/date";
import { useState, type ReactElement } from "react";
import { useTranslation } from "react-i18next";

import type { DateRange } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  Button,
  DateRangePanel,
  Icons,
  canApplyDateRange,
  type DateRangePanelDraft,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
  useIsMobile,
} from "@wealthfolio/ui";
import { Calendar as PeriodCalendar } from "@wealthfolio/ui/components/ui/calendar-rac";

import { monthKeyFromParts, monthRange, parseMonthKey } from "../lib/month-period";
import { MIN_CALENDAR_YEAR, yearRange } from "../lib/year-period";

function monthStart(monthKey: string | null | undefined): CalendarDate | null {
  const parts = parseMonthKey(monthKey);
  return parts ? new CalendarDate(parts.year, parts.month, 1) : null;
}

interface DatePeriodPickerProps {
  customMonth: string | null;
  customRange?: DateRange;
  customYear?: number | null;
  maxYear?: number;
  onCustomYearChange?: (year: number | null) => void;
  selectionLabel?: string;
  /** The last month that can be picked; none for no limit. */
  maxMonth?: string;
  onCustomMonthChange: (month: string | null) => void;
  onCustomRangeChange?: (range: DateRange | undefined) => void;
  /** Whether a custom range may keep one end only, as a filter's can. */
  allowOpenEnded?: boolean;
  /** "header" draws the trigger as the page-header date selector does: a plain icon button. */
  appearance?: "chart" | "header";
  /** Replaces the built-in trigger button. */
  trigger?: ReactElement;
  align?: "start" | "end";
}

export function DatePeriodPicker({
  customMonth,
  customRange,
  customYear = null,
  maxYear,
  onCustomYearChange,
  selectionLabel,
  maxMonth,
  onCustomMonthChange,
  onCustomRangeChange,
  allowOpenEnded = false,
  appearance = "chart",
  trigger: customTrigger,
  align = "end",
}: DatePeriodPickerProps) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const [mode, setMode] = useState("month");
  // The custom range being edited, applied only with Apply.
  const [draft, setDraft] = useState<DateRangePanelDraft>({ range: undefined, canApply: false });
  const active = !!customMonth || !!customRange || customYear !== null;
  const maxMonthStart = monthStart(maxMonth);

  const handleOpenChange = (next: boolean) => {
    if (next) {
      setMode(customRange ? "range" : customYear !== null ? "year" : "month");
      const seed =
        customRange ??
        (customYear !== null
          ? yearRange(customYear)
          : customMonth
            ? monthRange(customMonth)
            : undefined);
      setDraft({ range: seed, canApply: canApplyDateRange(seed, allowOpenEnded) });
    }
    setOpen(next);
  };
  const apply = () => {
    const { range } = draft;
    onCustomRangeChange?.(range ? { from: range.from, to: range.to } : undefined);
    setOpen(false);
  };
  const clear = () => {
    if (customYear !== null) onCustomYearChange?.(null);
    else if (customRange) onCustomRangeChange?.(undefined);
    else onCustomMonthChange(null);
    setOpen(false);
  };
  const trigger = customTrigger ?? (
    <Button
      type="button"
      data-no-swipe-drag
      variant={selectionLabel ? "ghost" : active ? "default" : "ghost"}
      // icon-xs keeps the icon button the size of the period pills beside it on a
      // phone, with an invisible 48px tap area, where icon grows it to 44px.
      size={selectionLabel ? "sm" : "icon-xs"}
      className={cn(
        "shrink-0 rounded-full",
        selectionLabel && "h-11 gap-1 px-2 font-medium sm:h-8",
        !selectionLabel && (appearance === "header" ? "w-9" : !active && "bg-muted"),
      )}
      aria-label={
        selectionLabel
          ? `${selectionLabel}, ${t("spending:period.selectDates")}`
          : t("spending:period.selectDates")
      }
    >
      {selectionLabel ? (
        <>
          <span>{selectionLabel}</span>
          <Icons.ChevronDown className="size-3" />
        </>
      ) : (
        <Icons.Calendar className="h-4 w-4" />
      )}
    </Button>
  );
  const content = (
    <div>
      {onCustomYearChange && mode !== "range" && (
        <div
          className="flex gap-5 px-4 pt-1"
          role="group"
          aria-label={t("spending:period.selectDates")}
        >
          {(["month", "year"] as const).map((value) => (
            <button
              key={value}
              type="button"
              aria-pressed={mode === value}
              onClick={() => setMode(value)}
              className={cn(
                "min-h-11 border-b-2 px-1 text-sm",
                mode === value
                  ? "text-foreground border-current font-medium"
                  : "text-muted-foreground border-transparent",
              )}
            >
              {t(value === "month" ? "spending:period.month" : "spending:period.year")}
            </button>
          ))}
        </div>
      )}
      {mode === "month" ? (
        <div className="flex justify-center p-3">
          <PeriodCalendar
            // One per mode, so each opens on its own level.
            key="month"
            aria-label={t("spending:period.month")}
            pickLevel="month"
            value={customYear === null ? monthStart(customMonth) : null}
            defaultFocusedValue={
              monthStart(customMonth) ??
              (customYear !== null ? new CalendarDate(customYear, 1, 1) : maxMonthStart) ??
              undefined
            }
            maxValue={maxMonthStart ? endOfMonth(maxMonthStart) : undefined}
            onPickPeriod={(start) => {
              onCustomMonthChange(monthKeyFromParts(start));
              setOpen(false);
            }}
          />
        </div>
      ) : mode === "year" && onCustomYearChange && maxYear !== undefined ? (
        <div className="flex justify-center p-3">
          <PeriodCalendar
            key="year"
            aria-label={t("spending:period.year")}
            pickLevel="year"
            value={customYear !== null ? new CalendarDate(customYear, 1, 1) : null}
            defaultFocusedValue={new CalendarDate(customYear ?? maxYear, 1, 1)}
            minValue={new CalendarDate(MIN_CALENDAR_YEAR, 1, 1)}
            maxValue={new CalendarDate(maxYear, 12, 31)}
            onPickPeriod={(start) => {
              onCustomYearChange(start.year);
              setOpen(false);
            }}
          />
        </div>
      ) : (
        <DateRangePanel
          className="p-4"
          defaultValue={draft.range}
          allowOpenEnded={allowOpenEnded}
          visibleMonths={isMobile ? 1 : 2}
          labels={{ start: t("spending:period.startDate"), end: t("spending:period.endDate") }}
          onChange={setDraft}
          onSubmit={apply}
        />
      )}
      <div className="border-border/60 flex items-center gap-1 border-t px-4 py-3">
        {onCustomRangeChange && (
          <button
            type="button"
            onClick={() => {
              // The panel reopens on the last complete dates, so Apply follows them.
              if (mode !== "range") {
                setDraft(({ range }) => ({
                  range,
                  canApply: canApplyDateRange(range, allowOpenEnded),
                }));
              }
              setMode(mode === "range" ? "month" : "range");
            }}
            className="text-muted-foreground hover:text-foreground focus-visible:ring-ring me-auto rounded-sm text-xs whitespace-nowrap underline decoration-current/40 underline-offset-4 transition-colors focus-visible:ring-2 focus-visible:outline-none"
          >
            {t(
              mode !== "range"
                ? "spending:period.chooseCustomDates"
                : "spending:period.chooseMonth",
            )}
          </button>
        )}
        {active && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-8 px-2 text-xs"
            onClick={clear}
          >
            {t("common:clear")}
          </Button>
        )}
        {mode === "range" && (
          <>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-8 px-2 text-xs"
              onClick={() => setOpen(false)}
            >
              {t("common:cancel")}
            </Button>
            <Button
              type="button"
              size="sm"
              className="h-8 px-3 text-xs"
              disabled={!draft.canApply}
              onClick={apply}
            >
              {t("common:apply")}
            </Button>
          </>
        )}
      </div>
    </div>
  );

  return isMobile ? (
    <Sheet open={open} onOpenChange={handleOpenChange}>
      <SheetTrigger render={trigger} />
      <SheetContent
        side="bottom"
        className="mx-1 overflow-y-auto rounded-t-4xl p-0 pb-2 [--overlay-max-height:90dvh]"
      >
        <SheetHeader className="border-border border-b px-5 py-4">
          <SheetTitle>{t("spending:period.selectDates")}</SheetTitle>
        </SheetHeader>
        {content}
      </SheetContent>
    </Sheet>
  ) : (
    <Popover open={open} onOpenChange={handleOpenChange}>
      <PopoverTrigger render={trigger} />
      <PopoverContent
        align={align}
        className={cn(
          "max-h-[var(--available-height)] overflow-y-auto p-0",
          mode === "range" ? "w-auto" : "w-72",
        )}
      >
        {content}
      </PopoverContent>
    </Popover>
  );
}
