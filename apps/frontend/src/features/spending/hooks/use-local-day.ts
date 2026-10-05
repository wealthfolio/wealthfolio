import { useEffect, useState } from "react";

import { formatZonedDateKey } from "../lib/timezone";

/** How often an open page checks whether the local day has changed. */
const DAY_CHECK_MS = 60_000;

/**
 * The local calendar day (`YYYY-MM-DD` in `timezone`), updated while the page
 * stays open, so day-bound figures (a budget's pace counts the days elapsed)
 * can follow midnight.
 */
export function useLocalDay(timezone?: string | null): string {
  const [dayKey, setDayKey] = useState(() => formatZonedDateKey(new Date(), timezone));
  useEffect(() => {
    const check = () => setDayKey(formatZonedDateKey(new Date(), timezone));
    check();
    const timer = window.setInterval(check, DAY_CHECK_MS);
    return () => window.clearInterval(timer);
  }, [timezone]);
  return dayKey;
}
