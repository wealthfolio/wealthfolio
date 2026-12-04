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

type PickerTab = "month" | "year" | "custom";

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
  defaultTab?: "month" | "custom";
  /** Stage a picked month or year for Apply in Custom. */
  confirmWholePeriod?: boolean;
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
  defaultTab = "month",
  confirmWholePeriod = false,
  presetIds,
  onPresetSelect,
}: DatePeriodPickerProps) {
  const { t } = useTranslation();
  const isMobile = useIsMobile();
  const { timezone } = useLocalizationSettings();
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<PickerTab>(defaultTab);
  const [preferredPreset, setPreferredPreset] = useState<DatePeriodPresetId>();
  const [rangeSession, setRangeSession] = useState(0);
  const [rangeAtOpen, setRangeAtOpen] = useState<DateRange>();
  const [editedDraft, setEditedDraft] = useState<DateRangePanelDraft>();
  const active = !!customMonth || !!customRange || customYear !== null;
  const maxMonthStart = monthStart(maxMonth);
  const customTabRef = useRef<HTMLButtonElement>(null);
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
  const showClear = (active || !!onClear) && !presets?.some(({ id }) => id === "all");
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
      setTab(customRange ? "custom" : customYear !== null ? "year" : defaultTab);
      setRangeAtOpen(currentRange);
      setEditedDraft(undefined);
    }
    setOpen(next);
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
  const draftAnchor = confirmWholePeriod ? (draftRange?.from ?? draftRange?.to) : undefined;
  const draftCalendarDate = draftAnchor
    ? new CalendarDate(draftAnchor.getFullYear(), draftAnchor.getMonth() + 1, draftAnchor.getDate())
    : undefined;
  const stagePeriod = (range: DateRangePanelValue) => {
    setRangeSession((session) => session + 1);
    setEditedDraft({ range, canApply: canApplyDateRange(range, allowOpenEnded) });
    setTab("custom");
    customTabRef.current?.focus({ preventScroll: true });
  };

  const renderTabPanel = (value: PickerTab) => {
    if (value === "month") {
      return (
        <div className="flex justify-center p-3">
          <PeriodCalendar
            aria-label={t("spending:period.month")}
            keepFieldFocus
            pickLevel="month"
            value={customYear === null ? monthStart(customMonth) : null}
            defaultFocusedValue={
              draftCalendarDate ??
              monthStart(customMonth) ??
              (customYear !== null ? new CalendarDate(customYear, 1, 1) : maxMonthStart) ??
              undefined
            }
            maxValue={maxMonthStart ? endOfMonth(maxMonthStart) : undefined}
            onPickPeriod={(start) => {
              const month = monthKeyFromParts(start);
              if (confirmWholePeriod) {
                stagePeriod(monthRange(month));
              } else {
                onCustomMonthChange(month);
                setOpen(false);
              }
            }}
          />
        </div>
      );
    }

    if (value === "year" && onCustomYearChange && maxYear !== undefined) {
      return (
        <div className="flex justify-center p-3">
          <PeriodCalendar
            aria-label={t("spending:period.year")}
            keepFieldFocus
            pickLevel="year"
            value={customYear !== null ? new CalendarDate(customYear, 1, 1) : null}
            defaultFocusedValue={
              draftCalendarDate &&
              draftCalendarDate.year >= MIN_CALENDAR_YEAR &&
              draftCalendarDate.year <= maxYear
                ? draftCalendarDate
                : new CalendarDate(customYear ?? maxYear, 1, 1)
            }
            minValue={new CalendarDate(MIN_CALENDAR_YEAR, 1, 1)}
            maxValue={new CalendarDate(maxYear, 12, 31)}
            onPickPeriod={(start) => {
              if (confirmWholePeriod) {
                stagePeriod(yearRange(start.year));
              } else {
                onCustomYearChange(start.year);
                setOpen(false);
              }
            }}
          />
        </div>
      );
    }

    return (
      <DateRangePanel
        key={rangeSession}
        className={cn(
          "mx-auto space-y-2 px-4 pt-2 pb-3",
          isMobile
            ? "w-71 max-w-full"
            : "[--calendar-day-size:2.125rem] [--calendar-month-gap:1rem] [&_input]:h-8",
        )}
        defaultValue={draftRange}
        allowOpenEnded={allowOpenEnded}
        visibleMonths={isMobile ? 1 : 2}
        independentEndpoints
        labels={{ start: t("spending:period.startDate"), end: t("spending:period.endDate") }}
        onChange={setEditedDraft}
        onSubmit={apply}
      />
    );
  };

  const footer = (showClear || tab === "custom") && (
    <div className="border-border/60 flex items-center justify-end gap-1 border-t px-4 py-2.5">
      {showClear && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="me-auto h-8 px-2 text-xs"
          onClick={clear}
        >
          {t("common:clear")}
        </Button>
      )}
      {tab === "custom" && (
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
      { value: "custom", label: "spending:period.custom" },
    ] as const
  ).filter(
    ({ value }) =>
      value === "month" ||
      (value === "year" ? onCustomYearChange && maxYear !== undefined : onCustomRangeChange),
  );

  const content = (
    <div>
      {!!presets?.length && (
        <div
          className={cn("flex flex-wrap gap-1.5 px-4 pt-3", isMobile && "mx-auto w-71 max-w-full")}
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
        </div>
      )}
      <Tabs value={tab} onValueChange={setTab}>
        <div
          className={cn(
            "mx-auto px-4",
            presets?.length ? "pt-2" : "pt-1.5",
            isMobile && "w-71 max-w-full",
          )}
        >
          <TabsList
            variant="line"
            className="border-border/60 flex h-auto w-full items-stretch justify-start gap-2 border-b p-0 max-lg:min-h-11 pointer-coarse:min-h-11"
            aria-label={t("spending:period.selectDates")}
          >
            {tabs.map(({ value, label }) => (
              <TabsTrigger
                key={value}
                ref={value === "custom" ? customTabRef : undefined}
                value={value}
                className="min-h-9 px-2 whitespace-normal group-data-horizontal/tabs:after:-bottom-px [&>span:last-child]:wrap-anywhere"
              >
                {t(label)}
              </TabsTrigger>
            ))}
          </TabsList>
        </div>
        {tabs.map(({ value }) => (
          <TabsContent key={value} value={value} className="mt-1" keepMounted={value === "custom"}>
            {(value === "custom" || tab === value) && renderTabPanel(value)}
            {tab === value && footer}
          </TabsContent>
        ))}
      </Tabs>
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
          tab === "custom" || presets?.length ? "w-131" : "w-72",
        )}
      >
        {content}
      </PopoverContent>
    </Popover>
  );
}
