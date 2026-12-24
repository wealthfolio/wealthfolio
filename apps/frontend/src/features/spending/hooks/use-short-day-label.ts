import { useDateFormatting } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";

import {
  addCalendarDays,
  formatZonedDateKey,
  getZonedDateParts,
  zonedCalendarDateBoundaryToDate,
} from "../lib/timezone";

const YEAR_MS = 365 * 24 * 60 * 60 * 1000;

/** Names a day (`YYYY-MM-DD` in `timezone`): Today, Yesterday, else a short date. */
export function useShortDayLabel(timezone: string | undefined): (dayKey: string) => string {
  const { t } = useTranslation();
  const { formatCalendarDate } = useDateFormatting();
  const now = new Date();
  const todayKey = formatZonedDateKey(now, timezone);
  const yesterdayKey = formatZonedDateKey(
    zonedCalendarDateBoundaryToDate(
      addCalendarDays(getZonedDateParts(now, timezone), -1),
      "start",
      timezone,
    ),
    timezone,
  );

  return (dayKey) => {
    if (dayKey === todayKey) return t("spending:dashboard.today");
    if (dayKey === yesterdayKey) return t("spending:dashboard.yesterday");
    return formatCalendarDate(dayKey, {
      weekday: "short",
      month: "short",
      day: "numeric",
      // Further back, the same day would name more than one year's.
      ...(Date.parse(todayKey) - Date.parse(dayKey) < YEAR_MS ? {} : { year: "numeric" }),
    });
  };
}
