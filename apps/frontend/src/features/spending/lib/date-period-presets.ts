import type { TFunction } from "i18next";

import { localDateFromParts } from "./month-period";
import { periodToReportsRange, type ReportsPeriod } from "./reports-period";
import { getZonedDateParts } from "./timezone";

const DATE_PERIOD_PRESETS = {
  all: { label: "ui:dateRange.presets.ALL", period: null },
  last7Days: { label: "spending:period.last7Days", period: "1W" },
  thisMonth: { label: "spending:period.thisMonth", period: "MTD" },
  lastMonth: { label: "spending:period.lastMonth", period: "LAST_MONTH" },
  last3Months: { label: "ui:dateRange.presets.3M", period: "3M" },
  yearToDate: { label: "ui:dateRange.presets.YTD", period: "YTD" },
} as const satisfies Record<string, { label: string; period: ReportsPeriod | null }>;

export type DatePeriodPresetId = keyof typeof DATE_PERIOD_PRESETS;

export function resolveDatePeriodPreset(
  id: DatePeriodPresetId,
  t: TFunction,
  timezone?: string,
  now?: Date,
) {
  const { label, period } = DATE_PERIOD_PRESETS[id];
  if (period === null) return { id, label: t(label), range: undefined };

  const { start, end } = periodToReportsRange(period, timezone, now);
  return {
    id,
    label: t(label),
    range: {
      from: localDateFromParts(getZonedDateParts(start, timezone)),
      to: localDateFromParts(getZonedDateParts(end, timezone)),
    },
  };
}
