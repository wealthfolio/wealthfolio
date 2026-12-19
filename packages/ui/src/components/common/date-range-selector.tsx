import * as React from "react";
import { useTranslation } from "react-i18next";
import { isSameDay } from "date-fns/isSameDay";
import { startOfYear } from "date-fns/startOfYear";
import { subDays } from "date-fns/subDays";
import { subMonths } from "date-fns/subMonths";
import { subYears } from "date-fns/subYears";
import { DateRange as DayPickerDateRange } from "react-day-picker";
import { useDateFormatting } from "../formatting-provider";
import { useIsMobile } from "../../hooks/use-mobile";
import { cn } from "../../lib/utils";
import { AnimatedToggleGroup } from "../ui/animated-toggle-group";
import { Button } from "../ui/button";
import { Calendar } from "../ui/calendar";
import { Icons } from "../ui/icons";
import { Popover, PopoverContent, PopoverTrigger } from "../ui/popover";
import { Sheet, SheetContent, SheetFooter, SheetHeader, SheetTitle, SheetTrigger } from "../ui/sheet";
import { YearPresets } from "./fork-year-presets";

// Define a generic DateRange type for this component
export interface DateRange {
  from: Date | undefined;
  to: Date | undefined;
}

const ranges = [
  {
    label: "1D",
    name: "Last Day",
    getValue: (asOf: Date) => ({ from: subDays(asOf, 1), to: asOf }),
  },
  {
    label: "1W",
    name: "Last Week",
    getValue: (asOf: Date) => ({ from: subDays(asOf, 7), to: asOf }),
  },
  {
    label: "1M",
    name: "Last Month",
    getValue: (asOf: Date) => ({ from: subMonths(asOf, 1), to: asOf }),
  },
  {
    label: "3M",
    name: "Last 3 Months",
    getValue: (asOf: Date) => ({ from: subMonths(asOf, 3), to: asOf }),
  },
  {
    label: "6M",
    name: "Last 6 Months",
    getValue: (asOf: Date) => ({ from: subMonths(asOf, 6), to: asOf }),
  },
  {
    label: "YTD",
    name: "Year to Date",
    getValue: (asOf: Date) => ({ from: startOfYear(asOf), to: asOf }),
  },
  {
    label: "1Y",
    name: "Last Year",
    getValue: (asOf: Date) => ({ from: subYears(asOf, 1), to: asOf }),
  },
  {
    label: "3Y",
    name: "Last 3 Years",
    getValue: (asOf: Date) => ({ from: subYears(asOf, 3), to: asOf }),
  },
  {
    label: "5Y",
    name: "Last 5 Years",
    getValue: (asOf: Date) => ({ from: subYears(asOf, 5), to: asOf }),
  },
  {
    label: "ALL",
    name: "All Time",
    getValue: (asOf: Date) => ({ from: new Date(1970, 0, 1), to: asOf }),
  },
] as const;

type DateRangePresetLabel = (typeof ranges)[number]["label"];

interface DateRangeSelectorProps {
  /** Calendar date used to anchor relative presets. */
  asOf?: Date;
  value: DateRange | undefined;
  onChange: (range: DateRange | undefined) => void;
  hiddenRanges?: readonly DateRangePresetLabel[];
  /** Show quick picks for this many calendar years (current year to date first) in the custom picker. */
  yearPresets?: number;
  /**
   * Earliest date represented by the ALL preset (e.g. the selected account's
   * first data point). Only affects what the calendar displays and anchors to;
   * the stored ALL value keeps its sentinel start so consumers can still
   * detect all-time ranges.
   */
  allTimeFrom?: Date;
  /** Whether a range starting on the legacy sentinel represents All Time. */
  useAllTimeSentinel?: boolean;
  renderCustomPicker?: (selection: {
    range: DateRange | undefined;
    isAllTime: boolean;
    isCustomRange: boolean;
  }) => React.ReactNode;
}

export function DateRangeSelector({
  value,
  onChange,
  hiddenRanges = [],
  asOf = new Date(),
  yearPresets = 0,
  allTimeFrom,
  useAllTimeSentinel = true,
  renderCustomPicker,
}: DateRangeSelectorProps) {
  const { t } = useTranslation();
  const formatting = useDateFormatting();
  const isMobile = useIsMobile();
  const [isCustomPickerOpen, setIsCustomPickerOpen] = React.useState(false);
  const [draftRange, setDraftRange] = React.useState<DateRange | undefined>(value);
  const visibleRanges = ranges.filter((range) => !hiddenRanges.includes(range.label));
  const allTimeRange = visibleRanges.find((range) => range.label === "ALL")?.getValue(asOf);

  // Helper function to compare dates ignoring time
  const compareDates = (date1: Date | undefined, date2: Date | undefined) => {
    if (!date1 || !date2) return false;
    return isSameDay(date1, date2);
  };

  const isAllTimeRange = (range: DateRange | undefined) => {
    if (!allTimeRange) return false;
    if (!range) return true;
    if (!useAllTimeSentinel) return false;
    const from = range.from;
    // Match the local and ISO/UTC sentinel constructors used by callers.
    return (
      !!from &&
      (compareDates(from, allTimeRange.from) ||
        (from.getUTCFullYear() === allTimeRange.from.getFullYear() &&
          from.getUTCMonth() === allTimeRange.from.getMonth() &&
          from.getUTCDate() === allTimeRange.from.getDate()))
    );
  };

  // Check if current range matches any predefined range and get the selected label
  const getSelectedRange = () => {
    if (isAllTimeRange(value)) {
      return "ALL";
    }

    const selected = visibleRanges.find((range) => {
      if (range.label === "ALL") return false;
      const predefinedRange = range.getValue(asOf);
      return compareDates(value?.from, predefinedRange.from) && compareDates(value?.to, predefinedRange.to);
    });
    return selected?.label;
  };

  const selectedLabel = getSelectedRange();
  const isCustomRange = !selectedLabel;
  const isDraftRangeComplete = !draftRange || (!!draftRange.from && !!draftRange.to);
  // Keep the sentinel in selections and drafts. Only the calendar and its date
  // labels use the loaded start; without history, open at asOf instead of 1970.
  const displayRange = (range: DateRange | undefined) =>
    isAllTimeRange(range) ? { from: allTimeFrom, to: asOf } : range;
  const calendarRange = displayRange(value);
  const draftCalendarRange = displayRange(draftRange);
  const appliedDraftRange = draftRange ?? allTimeRange;

  const handleCustomPickerOpenChange = (open: boolean) => {
    if (open) {
      setDraftRange(value ?? allTimeRange);
    }
    setIsCustomPickerOpen(open);
  };

  const handleApplyDraftRange = () => {
    if (!isDraftRangeComplete) return;
    onChange(appliedDraftRange);
    setIsCustomPickerOpen(false);
  };

  const formatRangeDate = (date: Date | undefined) =>
    date
      ? formatting.formatCalendarDate(
          { year: date.getFullYear(), month: date.getMonth() + 1, day: date.getDate() },
          { month: "short", day: "numeric", year: "numeric" },
        )
      : t("ui:dateRange.notSet", "Not set");

  const triggerButton = (
    <Button
      type="button"
      variant={isCustomRange ? "default" : "ghost"}
      size="sm"
      className={cn(
        "h-8 w-9 rounded-full p-0",
        isCustomRange && "bg-primary text-primary-foreground hover:bg-primary/90",
      )}
      aria-label={t("ui:dateRange.chooseCustom", "Choose custom date range")}
    >
      <Icons.Calendar className="h-4 w-4" />
    </Button>
  );

  return (
    // data-no-swipe-drag: on a swipe page, a sideways drag scrolls the presets instead of
    // switching the page's view.
    <div className="flex items-center space-x-1" data-no-swipe-drag>
      <AnimatedToggleGroup
        items={visibleRanges.map((range) => ({
          value: range.label,
          label: range.label,
          title: t("ui:dateRange.presets." + range.label, range.name),
        }))}
        // Null keeps the group controlled, so a custom range highlights no preset.
        value={selectedLabel ?? null}
        onValueChange={(newValue) => {
          if (!newValue) {
            return;
          }
          const selectedRange = visibleRanges.find((r) => r.label === newValue);
          if (selectedRange) {
            onChange(selectedRange.getValue(asOf));
          }
        }}
        size={isMobile ? "compact" : "sm"}
        variant="secondary"
      />

      {renderCustomPicker ? (
        renderCustomPicker({ range: calendarRange, isAllTime: selectedLabel === "ALL", isCustomRange })
      ) : isMobile ? (
        <Sheet open={isCustomPickerOpen} onOpenChange={handleCustomPickerOpenChange}>
          <SheetTrigger render={triggerButton} />
          <SheetContent side="bottom" className="mx-1 flex flex-col rounded-t-4xl p-0 [--overlay-max-height:85vh]">
            <SheetHeader className="border-border border-b px-6 py-4">
              <SheetTitle>{t("ui:dateRange.customRange", "Custom range")}</SheetTitle>
            </SheetHeader>

            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">
              {yearPresets > 0 && (
                <div className="mb-4">
                  <YearPresets count={yearPresets} asOf={asOf} selected={draftRange} onPick={setDraftRange} />
                </div>
              )}
              <div className="grid grid-cols-2 gap-3">
                <div className="border-border/70 bg-muted/30 rounded-lg border px-3 py-2">
                  <div className="text-muted-foreground text-xs font-medium">{t("ui:dateRange.start", "Start")}</div>
                  <div className="text-foreground mt-1 truncate text-sm font-medium">
                    {formatRangeDate(draftCalendarRange?.from)}
                  </div>
                </div>
                <div className="border-border/70 bg-muted/30 rounded-lg border px-3 py-2">
                  <div className="text-muted-foreground text-xs font-medium">{t("ui:dateRange.end", "End")}</div>
                  <div className="text-foreground mt-1 truncate text-sm font-medium">
                    {formatRangeDate(draftCalendarRange?.to)}
                  </div>
                </div>
              </div>

              <div className="mt-5 flex justify-center">
                <Calendar
                  // defaultMonth is read on mount. Refresh an untouched ALL
                  // calendar when its history loads, while preserving edits.
                  key={isAllTimeRange(draftRange) ? allTimeFrom?.getTime() : undefined}
                  mode="range"
                  defaultMonth={draftCalendarRange?.from ?? asOf}
                  selected={draftCalendarRange as DayPickerDateRange | undefined}
                  onSelect={(selectedRange: DayPickerDateRange | undefined) => {
                    setDraftRange(selectedRange as DateRange | undefined);
                  }}
                  numberOfMonths={1}
                  className="p-0 [--cell-size:2.5rem]"
                />
              </div>
            </div>

            <SheetFooter className="border-border flex-row gap-2 border-t px-6 py-4 pb-4">
              <Button
                type="button"
                variant="ghost"
                className="text-muted-foreground hover:text-foreground"
                onClick={() => setDraftRange(allTimeRange)}
                disabled={!draftRange && !allTimeRange}
              >
                {t("ui:dateRange.clear", "Clear")}
              </Button>
              <Button
                type="button"
                className="ms-auto"
                onClick={handleApplyDraftRange}
                disabled={!isDraftRangeComplete}
              >
                {t("ui:dateRange.done", "Done")}
              </Button>
            </SheetFooter>
          </SheetContent>
        </Sheet>
      ) : (
        <Popover open={isCustomPickerOpen} onOpenChange={setIsCustomPickerOpen}>
          <PopoverTrigger render={triggerButton} />
          <PopoverContent
            className="max-h-[min(var(--available-height,80vh),80vh)] w-auto overflow-y-auto overscroll-contain p-0 [-webkit-overflow-scrolling:touch]"
            align="end"
          >
            {yearPresets > 0 && (
              <div className="border-border border-b p-3">
                <YearPresets
                  count={yearPresets}
                  asOf={asOf}
                  selected={value}
                  onPick={(range) => {
                    onChange(range);
                    setIsCustomPickerOpen(false);
                  }}
                />
              </div>
            )}
            <Calendar
              key={isAllTimeRange(value) ? allTimeFrom?.getTime() : undefined}
              mode="range"
              defaultMonth={calendarRange?.from ?? asOf}
              selected={calendarRange as DayPickerDateRange | undefined}
              onSelect={(selectedRange: DayPickerDateRange | undefined) => {
                onChange(selectedRange as DateRange | undefined);
              }}
              numberOfMonths={3}
            />
          </PopoverContent>
        </Popover>
      )}
    </div>
  );
}
