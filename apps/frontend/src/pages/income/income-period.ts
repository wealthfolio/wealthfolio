import { parseSpendingDate } from "@/features/spending/lib/date-range-params";
import { monthRange, parseMonthKey } from "@/features/spending/lib/month-period";
import { parseCalendarYear, yearRange } from "@/features/spending/lib/year-period";
import { isAllTimeDateRange } from "@/lib/performance-date-range";
import type { DateRange } from "@/lib/types";
import { formatDateISO, parseLocalDate } from "@/lib/utils";
import { addDays, startOfYear, subYears } from "date-fns";

const PRESET_YEARS = { "1Y": 1, "3Y": 3, "5Y": 5 } as const;

export type IncomePresetCode = "YTD" | keyof typeof PRESET_YEARS | "ALL";

/** Dates are `YYYY-MM-DD` strings so stored state keeps them as calendar days. */
export type IncomePeriod =
  | { kind: "preset"; code: IncomePresetCode }
  | { kind: "month"; monthKey: string }
  | { kind: "year"; year: number }
  | { kind: "range"; from: string; to: string };

export const DEFAULT_INCOME_PERIOD: IncomePeriod = { kind: "preset", code: "1Y" };

/** Income comes in too rarely to compare days, weeks or a few months. */
export const INCOME_HIDDEN_DATE_RANGES = ["1D", "1W", "1M", "3M", "6M"] as const;

const ALL_TIME_START = new Date(1970, 0, 1);

export interface IncomePeriodView {
  period: IncomePeriod;
  /** What the period selector shows. */
  range: DateRange;
  /** First day to ask for; none is all time. */
  startDate?: string;
  /** Last day to ask for; none is today, on the backend's calendar. */
  endDate?: string;
}

function presetView(code: IncomePresetCode, today: Date): IncomePeriodView {
  const period: IncomePeriod = { kind: "preset", code };
  if (code === "ALL") return { period, range: { from: ALL_TIME_START, to: today } };
  if (code === "YTD") {
    const from = startOfYear(today);
    return { period, range: { from, to: today }, startDate: formatDateISO(from) };
  }
  const from = subYears(today, PRESET_YEARS[code]);
  // The selector's range starts on today's date some years ago. Income counts
  // both ends, so that day would be in this period and in the one before.
  return {
    period,
    range: { from, to: today },
    startDate: formatDateISO(addDays(from, 1)),
  };
}

function datesView(
  period: IncomePeriod,
  range: DateRange,
  todayISO: string,
): IncomePeriodView | null {
  if (!range.from || !range.to || range.from > range.to) return null;
  // No income has come in yet.
  if (formatDateISO(range.from) > todayISO) return null;
  return {
    period,
    range,
    startDate: formatDateISO(range.from),
    endDate: formatDateISO(range.to),
  };
}

function storedView(period: IncomePeriod, todayISO: string): IncomePeriodView | null {
  switch (period?.kind) {
    case "preset":
      return ["YTD", "1Y", "3Y", "5Y", "ALL"].includes(period.code)
        ? presetView(period.code, parseLocalDate(todayISO))
        : null;
    case "month":
      return typeof period.monthKey === "string" && parseMonthKey(period.monthKey)
        ? datesView(period, monthRange(period.monthKey), todayISO)
        : null;
    case "year": {
      const year = parseCalendarYear(period.year, todayISO);
      return year === null ? null : datesView(period, yearRange(year), todayISO);
    }
    case "range": {
      if (typeof period.from !== "string" || typeof period.to !== "string") return null;
      return datesView(
        period,
        {
          from: parseSpendingDate(period.from) ?? undefined,
          to: parseSpendingDate(period.to) ?? undefined,
        },
        todayISO,
      );
    }
    default:
      return null;
  }
}

/** What to show for a stored period; one that can't be read shows the default. */
export function incomePeriodView(period: IncomePeriod, todayISO: string): IncomePeriodView {
  return storedView(period, todayISO) ?? presetView("1Y", parseLocalDate(todayISO));
}

/** The period for dates picked on the selector: a preset when they match one. */
export function incomePeriodForRange(
  range: DateRange | undefined,
  todayISO: string,
): IncomePeriod | null {
  if (!range?.from || isAllTimeDateRange(range)) return { kind: "preset", code: "ALL" };
  if (!range.to) return null;
  const from = formatDateISO(range.from);
  const to = formatDateISO(range.to);
  const today = parseLocalDate(todayISO);
  for (const code of ["YTD", "1Y", "3Y", "5Y"] as const) {
    const preset = presetView(code, today).range;
    if (preset.from && formatDateISO(preset.from) === from && todayISO === to) {
      return { kind: "preset", code };
    }
  }
  return { kind: "range", from, to };
}
