import type { TFunction } from "i18next";
import type { DateRange } from "react-day-picker";
import { useTranslation } from "react-i18next";

import { cn } from "@/lib/utils";
import {
  Badge,
  Button,
  Icons,
  Separator,
  calendarDateFromLocalDate,
  useDateFormatting,
  type FormattingApi,
} from "@wealthfolio/ui";

import { monthRange } from "../lib/month-period";
import { yearRange } from "../lib/year-period";
import { DatePeriodPicker } from "./date-period-picker";

interface DateRangeFilterProps {
  value: DateRange | undefined;
  onChange: (next: DateRange | undefined) => void;
  title?: string;
}

/** The range in the formatting region's own words, with both years when they differ. */
function summarize(
  range: DateRange | undefined,
  t: TFunction,
  formatting: Pick<FormattingApi, "formatCalendarDate" | "formatCalendarDateRange">,
): string | null {
  const { from, to } = range ?? {};
  if (from && to) {
    return formatting.formatCalendarDateRange(
      calendarDateFromLocalDate(from),
      calendarDateFromLocalDate(to),
      from.getFullYear() === to.getFullYear()
        ? { month: "short", day: "numeric" }
        : { month: "short", day: "numeric", year: "numeric" },
    );
  }
  if (from) {
    return t("spending:common.from", {
      date: formatting.formatCalendarDate(calendarDateFromLocalDate(from)),
    });
  }
  if (to) {
    return t("spending:common.until", {
      date: formatting.formatCalendarDate(calendarDateFromLocalDate(to)),
    });
  }
  return null;
}

/**
 * The Date filter of a toolbar: a button that opens the period picker, where a
 * whole month or year, or a custom range with either end open, can be chosen.
 */
export function DateRangeFilter({ value, onChange, title }: DateRangeFilterProps) {
  const formatting = useDateFormatting();
  const { t } = useTranslation();
  const isActive = !!value?.from || !!value?.to;
  const summary = summarize(value, t, formatting);
  const label = title ?? t("common:date");

  return (
    <DatePeriodPicker
      customMonth={null}
      customRange={isActive ? { from: value?.from, to: value?.to } : undefined}
      customYear={null}
      maxYear={new Date().getFullYear()}
      allowOpenEnded
      align="start"
      onCustomMonthChange={(month) => onChange(month ? monthRange(month) : undefined)}
      onCustomYearChange={(year) => onChange(year !== null ? yearRange(year) : undefined)}
      onCustomRangeChange={(range) => onChange(range?.from || range?.to ? range : undefined)}
      trigger={
        <Button
          variant="outline"
          size="sm"
          className={cn(
            "h-8 gap-1.5 rounded-md border-[1.5px] border-none px-3 py-1 text-sm font-medium",
            isActive ? "bg-muted/40" : "shadow-inner-xs bg-muted/90",
          )}
        >
          <Icons.PlusCircle className="me-2 h-4 w-4" />
          {label}
          {isActive && summary && (
            <>
              <Separator orientation="vertical" className="mx-2 h-4" />
              <Badge variant="secondary" className="text-foreground rounded-sm px-1 font-normal">
                {/* Isolated, so a right-to-left page keeps the range in its own order. */}
                <bdi>{summary}</bdi>
              </Badge>
            </>
          )}
        </Button>
      }
    />
  );
}
