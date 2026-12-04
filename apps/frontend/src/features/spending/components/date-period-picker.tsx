import { CalendarDate, endOfMonth } from "@internationalized/date";
import { isSameDay } from "date-fns";
import { useRef, useState, type ReactElement } from "react";
import { useTranslation } from "react-i18next";

import type { DateRange } from "@/lib/types";
import { cn } from "@/lib/utils";
import {
  Button,
  DateRangePanel,
  Icons,
  canApplyDateRange,
  type DateRangePanelDraft,
  type DateRangePanelValue,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  useIsMobile,
  useLocalizationSettings,
} from "@wealthfolio/ui";
import { Calendar as PeriodCalendar } from "@wealthfolio/ui/components/ui/calendar-rac";

import { resolveDatePeriodPreset, type DatePeriodPresetId } from "../lib/date-period-presets";
import { monthKeyFromParts, monthRange, parseMonthKey } from "../lib/month-period";
import { MIN_CALENDAR_YEAR, yearRange } from "../lib/year-period";

function monthStart(monthKey: string | null | undefined): CalendarDate | null {
  const parts = parseMonthKey(monthKey);
  return parts ? new CalendarDate(parts.year, parts.month, 1) : null;
}

function sameEndpoint(first: Date | undefined, second: Date | undefined) {
  return first && second ? isSameDay(first, second) : first === second;
}

type PickerMode = "range" | "month" | "year";

interface DatePeriodPickerProps {
  customMonth: string | null;
  customRange?: DateRange;
  /** Dates to seed Custom with while a preset is selected. */
  initialCustomRange?: DateRange;
  customYear?: number | null;
  maxYear?: number;
  onCustomYearChange?: (year: number | null) => void;
  selectionLabel?: string;
  /** The last month that can be picked; none for no limit. */
  maxMonth?: string;
  onCustomMonthChange: (month: string | null) => void;
  onCustomRangeChange?: (range: DateRange | undefined) => void;
  onClear?: () => void;
  /** Whether a custom range may keep one end only, as a filter's can. */
  allowOpenEnded?: boolean;
  /** "header" draws the trigger as the page-header date selector does: a plain icon button. */
  appearance?: "chart" | "header";
  /** Replaces the built-in trigger with a button that can display the active preset. */
  trigger?: ReactElement | ((presetLabel: string | undefined) => ReactElement);
  align?: "start" | "end";
  layout?: "default" | "inline-range" | "tabs";
  /** Show separate month and year navigation buttons in the custom calendar. */
  directMonthYearJumps?: boolean;
  presetIds?: readonly DatePeriodPresetId[];
  onPresetSelect?: (preset: DatePeriodPresetId, range: DateRange | undefined) => void;
}

export function DatePeriodPicker({
  customMonth,
  customRange,
  initialCustomRange,
  customYear = null,
  maxYear,
  onCustomYearChange,
  selectionLabel,
  maxMonth,
  onCustomMonthChange,
  onCustomRangeChange,
  onClear,
  allowOpenEnded = false,
  appearance = "chart",
  trigger: customTrigger,
  align = "end",
  layout = "default",
  directMonthYearJumps,
  presetIds,
  onPresetSelect,
}: DatePeriodPickerProps) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const { timezone } = useLocalizationSettings();
  const [open, setOpen] = useState(false);
  const [mode, setMode] = useState<PickerMode>("month");
  const [preferredPreset, setPreferredPreset] = useState<DatePeriodPresetId>();
  const [rangeSession, setRangeSession] = useState(0);
  const [rangeAtOpen, setRangeAtOpen] = useState<DateRange>();
  const [editedDraft, setEditedDraft] = useState<DateRangePanelDraft>();
  const active = !!customMonth || !!customRange || customYear !== null;
  const maxMonthStart = monthStart(maxMonth);
  const monthOrYearButton = useRef<HTMLButtonElement>(null);
  const inlineRange = layout === "inline-range";
  const showClear = !inlineRange && (active || !!onClear);
  const tabbed = layout === "tabs";
  const compactRange = inlineRange || tabbed;
  const choosingPeriod = inlineRange && mode !== "range";
  const currentRange =
    customRange ??
    (customYear !== null
      ? yearRange(customYear)
      : customMonth
        ? monthRange(customMonth)
        : undefined);
  // A preset's history start can arrive after the picker opens. Use the latest
  // seed until the user edits the draft, even if they are already in Custom.
  const seedRange = rangeAtOpen ?? initialCustomRange;
  const draftRange = editedDraft ? editedDraft.range : seedRange;
  const canApply = editedDraft?.canApply ?? canApplyDateRange(seedRange, allowOpenEnded);
  const now = new Date();
  const presets = onPresetSelect
    ? presetIds?.map((id) => resolveDatePeriodPreset(id, t, timezone, now))
    : undefined;
  const matchingPresets = presets?.filter(
    ({ range }) =>
      sameEndpoint(range?.from, currentRange?.from) && sameEndpoint(range?.to, currentRange?.to),
  );
  const selectedPreset =
    matchingPresets?.find(({ id }) => id === preferredPreset) ?? matchingPresets?.[0];
  const triggerLabel = selectedPreset?.label ?? selectionLabel;

  const handleOpenChange = (next: boolean) => {
    if (next) {
      // The overlay can still be mounted if it is reopened during its exit animation.
      setRangeSession((session) => session + 1);
      setMode(inlineRange || customRange ? "range" : customYear !== null ? "year" : "month");
      setRangeAtOpen(currentRange);
      setEditedDraft(undefined);
    }
    setOpen(next);
  };
  const showCustomDates = () => {
    setEditedDraft(
      (previous) =>
        previous && { ...previous, canApply: canApplyDateRange(previous.range, allowOpenEnded) },
    );
    setMode("range");
  };
  const apply = () => {
    if (!canApply) return;
    onCustomRangeChange?.(draftRange ? { from: draftRange.from, to: draftRange.to } : undefined);
    setOpen(false);
  };
  const clear = () => {
    if (onClear) onClear();
    else if (customYear !== null) onCustomYearChange?.(null);
    else if (customRange) onCustomRangeChange?.(undefined);
    else onCustomMonthChange(null);
    setOpen(false);
  };
  const trigger = (typeof customTrigger === "function"
    ? customTrigger(selectedPreset?.label)
    : customTrigger) ?? (
    <Button
      type="button"
      data-no-swipe-drag
      variant={triggerLabel ? "ghost" : active ? "default" : "ghost"}
      // icon-xs keeps the icon button the size of the period pills beside it on a
      // phone, with an invisible 48px tap area, where icon grows it to 44px.
      size={triggerLabel ? "sm" : "icon-xs"}
      className={cn(
        "shrink-0 rounded-full",
        triggerLabel && "h-11 gap-1 px-2 font-medium sm:h-8",
        !triggerLabel && (appearance === "header" ? "w-9" : !active && "bg-muted"),
      )}
      aria-label={
        triggerLabel
          ? `${triggerLabel}, ${t("spending:period.selectDates")}`
          : t("spending:period.selectDates")
      }
    >
      {triggerLabel ? (
        <>
          <span>{triggerLabel}</span>
          <Icons.ChevronDown className="size-3" />
        </>
      ) : (
        <Icons.Calendar className="h-4 w-4" />
      )}
    </Button>
  );
  const periodTabs = onCustomYearChange && (
    <div
      className={cn(
        "flex gap-5",
        inlineRange ? "bg-muted/70 mb-1 w-fit gap-1 rounded-lg p-1" : "px-4 pt-1",
      )}
      role="group"
      aria-label={t(inlineRange ? "spending:period.monthOrYear" : "spending:period.selectDates")}
    >
      {(["month", "year"] as const).map((value) => (
        <button
          key={value}
          type="button"
          aria-pressed={mode === value}
          onClick={() => setMode(value)}
          className={cn(
            inlineRange ? "h-8 rounded-md px-3 text-sm" : "min-h-11 border-b-2 px-1 text-sm",
            mode === value
              ? inlineRange
                ? "bg-background text-foreground font-medium shadow-xs"
                : "text-foreground border-current font-medium"
              : "text-muted-foreground border-transparent",
          )}
        >
          {t(value === "month" ? "spending:period.month" : "spending:period.year")}
        </button>
      ))}
    </div>
  );

  const renderPeriodCalendar = (inline?: {
    focusedDate: CalendarDate;
    selectRange: (range: DateRangePanelValue) => void;
  }) => {
    if (mode === "month") {
      return (
        <PeriodCalendar
          key="month"
          aria-label={t("spending:period.month")}
          keepFieldFocus={tabbed}
          pickLevel="month"
          value={customYear === null ? monthStart(customMonth) : null}
          defaultFocusedValue={
            inline?.focusedDate ??
            monthStart(customMonth) ??
            (customYear !== null ? new CalendarDate(customYear, 1, 1) : maxMonthStart) ??
            undefined
          }
          maxValue={maxMonthStart ? endOfMonth(maxMonthStart) : undefined}
          onPickPeriod={(start) => {
            const month = monthKeyFromParts(start);
            if (inline) {
              inline.selectRange(monthRange(month));
            } else {
              onCustomMonthChange(month);
              setOpen(false);
            }
          }}
        />
      );
    }

    if (mode === "year" && onCustomYearChange && maxYear !== undefined) {
      return (
        <PeriodCalendar
          key="year"
          aria-label={t("spending:period.year")}
          keepFieldFocus={tabbed}
          pickLevel="year"
          value={customYear !== null ? new CalendarDate(customYear, 1, 1) : null}
          defaultFocusedValue={
            inline &&
            inline.focusedDate.year >= MIN_CALENDAR_YEAR &&
            inline.focusedDate.year <= maxYear
              ? inline.focusedDate
              : new CalendarDate(customYear ?? maxYear, 1, 1)
          }
          minValue={new CalendarDate(MIN_CALENDAR_YEAR, 1, 1)}
          maxValue={new CalendarDate(maxYear, 12, 31)}
          onPickPeriod={(start) => {
            if (inline) {
              inline.selectRange(yearRange(start.year));
            } else {
              onCustomYearChange(start.year);
              setOpen(false);
            }
          }}
        />
      );
    }
  };

  const closePeriodPicker = () => {
    setMode("range");
    monthOrYearButton.current?.focus({ preventScroll: true });
  };

  const pickerPanel =
    !inlineRange && mode !== "range" ? (
      <div className="flex justify-center p-3">{renderPeriodCalendar()}</div>
    ) : (
      <DateRangePanel
        key={rangeSession}
        className={cn(
          compactRange ? "mx-auto space-y-2 px-4 pt-2 pb-3" : "p-4",
          compactRange &&
            (isMobile
              ? "w-71 max-w-full"
              : "[--calendar-day-size:2rem] [--calendar-month-gap:0.75rem] [&_input]:h-8"),
        )}
        defaultValue={draftRange}
        allowOpenEnded={allowOpenEnded}
        visibleMonths={isMobile ? 1 : 2}
        independentEndpoints={inlineRange}
        directMonthYearJumps={directMonthYearJumps}
        renderCalendarPane={
          inlineRange
            ? (focusedDate, selectRange) =>
                choosingPeriod && (
                  <div
                    className={cn(
                      "flex flex-col items-center [--calendar-period-gap:0.125rem]",
                      isMobile
                        ? "[--calendar-period-cell-height:2.75rem]"
                        : "[--calendar-period-cell-height:2.375rem]",
                    )}
                    onKeyDown={(event) => {
                      if (event.key !== "Escape") return;
                      event.preventDefault();
                      event.stopPropagation();
                      closePeriodPicker();
                    }}
                  >
                    {periodTabs}
                    {renderPeriodCalendar({
                      focusedDate,
                      selectRange: (range) => {
                        selectRange(range);
                        closePeriodPicker();
                      },
                    })}
                  </div>
                )
            : undefined
        }
        labels={{ start: t("spending:period.startDate"), end: t("spending:period.endDate") }}
        onChange={setEditedDraft}
        onSubmit={apply}
      />
    );

  const footer = (!tabbed || showClear || mode === "range") && (
    <div
      className={cn(
        "border-border/60 flex items-center gap-1 border-t px-4 py-3",
        compactRange && "justify-end py-2.5",
      )}
    >
      {!inlineRange && !tabbed && onCustomRangeChange && (
        <button
          type="button"
          onClick={mode === "range" ? () => setMode("month") : showCustomDates}
          className="text-muted-foreground hover:text-foreground focus-visible:ring-ring me-auto rounded-sm text-xs whitespace-nowrap underline decoration-current/40 underline-offset-4 transition-colors focus-visible:ring-2 focus-visible:outline-none"
        >
          {t(
            mode !== "range" ? "spending:period.chooseCustomDates" : "spending:period.chooseMonth",
          )}
        </button>
      )}
      {showClear && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className={cn("h-8 px-2 text-xs", tabbed && "me-auto")}
          onClick={clear}
        >
          {t("common:clear")}
        </Button>
      )}
      {(inlineRange || mode === "range") && (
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
            disabled={!canApply}
            onClick={apply}
          >
            {t("common:apply")}
          </Button>
        </>
      )}
    </div>
  );

  const tabs = (
    [
      { value: "month", label: "spending:period.month" },
      { value: "year", label: "spending:period.year" },
      { value: "range", label: "spending:period.custom" },
    ] as const
  ).filter(
    ({ value }) =>
      value === "month" || (value === "year" ? onCustomYearChange : onCustomRangeChange),
  );

  const content = (
    <div>
      {(!!presets?.length || inlineRange) && (
        <div
          className={cn(
            "flex flex-wrap gap-1.5 px-4 pt-4",
            inlineRange && "pt-3",
            inlineRange && isMobile && "mx-auto w-71 max-w-full",
          )}
          role="group"
          aria-label={t("spending:period.selectDates")}
        >
          {presets?.map(({ id, label, range }) => (
            <Button
              key={id}
              type="button"
              variant={id === selectedPreset?.id ? "secondary" : "outline"}
              size="sm"
              aria-pressed={id === selectedPreset?.id}
              className="h-9 px-2.5 text-xs sm:h-8"
              onClick={() => {
                setPreferredPreset(id);
                onPresetSelect?.(id, range);
                setOpen(false);
              }}
            >
              {label}
            </Button>
          ))}
          {inlineRange && (
            <Button
              ref={monthOrYearButton}
              type="button"
              variant={choosingPeriod ? "secondary" : "outline"}
              size="sm"
              className="h-9 px-2.5 text-xs sm:h-8"
              aria-expanded={choosingPeriod}
              onClick={() => setMode(choosingPeriod ? "range" : "month")}
            >
              {t("spending:period.monthOrYear")}
              <Icons.ChevronDown
                className={cn("size-3", choosingPeriod && "rotate-180")}
                aria-hidden
              />
            </Button>
          )}
        </div>
      )}
      {tabbed ? (
        <Tabs
          value={mode}
          onValueChange={(value: PickerMode) =>
            value === "range" ? showCustomDates() : setMode(value)
          }
        >
          <TabsList
            variant="line"
            className="mx-4 gap-2 px-0"
            aria-label={t("spending:period.selectDates")}
          >
            {tabs.map(({ value, label }) => (
              <TabsTrigger key={value} value={value} className="px-2">
                {t(label)}
              </TabsTrigger>
            ))}
          </TabsList>
          {tabs.map(({ value }) => (
            <TabsContent key={value} value={value} className="mt-1">
              {mode === value && (
                <>
                  {pickerPanel}
                  {footer}
                </>
              )}
            </TabsContent>
          ))}
        </Tabs>
      ) : (
        <>
          {!inlineRange && mode !== "range" && periodTabs}
          {pickerPanel}
          {footer}
        </>
      )}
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
          mode !== "range" && !inlineRange ? "w-72" : compactRange ? "w-123" : "w-auto",
        )}
      >
        {content}
      </PopoverContent>
    </Popover>
  );
}
