import type { DateRange } from "react-day-picker";

import { formatDateISO } from "@/lib/utils";

/** Stored date filter of the Activity page, shared by its Investments and Spending tabs. */
export const ACTIVITY_DATE_RANGE_KEY = "activity-filter-date-range";

export interface ActivityDateRangeFilter {
  from?: string;
  to?: string;
}

function parseLocalDate(value?: string): Date | undefined {
  if (!value) return undefined;
  const [year, month, day] = value.split("-").map(Number);
  if (!year || !month || !day) return undefined;
  return new Date(year, month - 1, day);
}

export function toDateRange(value: ActivityDateRangeFilter): DateRange | undefined {
  const from = parseLocalDate(value.from);
  const to = parseLocalDate(value.to);
  return from || to ? { from, to } : undefined;
}

export function fromDateRange(range: DateRange | undefined): ActivityDateRangeFilter {
  return {
    ...(range?.from ? { from: formatDateISO(range.from) } : {}),
    ...(range?.to ? { to: formatDateISO(range.to) } : {}),
  };
}
