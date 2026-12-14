import { logger } from "@/adapters";
import { dateFnsLocaleFor } from "@wealthfolio/ui/hooks/use-date-fns-locale";
import { getQuoteUnitCurrency } from "@wealthfolio/ui/lib/currencies";
import type { FormattingApi } from "@wealthfolio/ui/lib/formatting";
import { type ClassValue, clsx } from "clsx";
// By subpath: the date-fns index loads every function, and most tests reach this file.
import { format } from "date-fns/format";
import { formatDistanceToNow as formatDistanceToNowDateFns } from "date-fns/formatDistanceToNow";
import { isValid } from "date-fns/isValid";
import { parse } from "date-fns/parse";
import { parseISO } from "date-fns/parseISO";
import { twMerge } from "tailwind-merge";
import { DECIMAL_PRECISION } from "./constants";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** Field order of a purely numeric date such as "03/08/2026". */
export type DateOrder = "DMY" | "MDY";

/**
 * Numeric dates the formats below can actually parse: two small fields, a
 * repeated separator, and a two- or four-digit year. Detection deliberately
 * matches no more than parsing supports.
 */
const NUMERIC_DATE_RE = /^(\d{1,2})([/.-])(\d{1,2})\2(\d{4}|\d{2})(?:\D|$)/;

/**
 * The two field orders NUMERIC_DATE_RE can report, each covering every
 * separator that regex accepts, so anything detection resolves is also
 * parseable. Keep the two lists mirror images of each other.
 */
export const MONTH_FIRST_NUMERIC_FORMATS = [
  "MM/dd/yyyy", // "05/01/2024" - US Standard
  "M/d/yyyy", // "5/1/2024" - US Relaxed
  "MM.dd.yyyy", // "05.01.2024"
  "M.d.yyyy", // "5.1.2024"
  "MM-dd-yyyy", // "05-01-2024"
  "M-d-yyyy", // "5-1-2024"
  "MM/dd/yy", // "05/01/24"
  "MM.dd.yy", // "05.01.24"
  "MM-dd-yy", // "05-01-24"
];

export const DAY_FIRST_NUMERIC_FORMATS = [
  "dd/MM/yyyy", // "01/05/2024" - UK/EU Standard
  "d/M/yyyy", // "1/5/2024" - UK/EU Relaxed
  "dd.MM.yyyy", // "01.05.2024" - German/Swiss/Russian
  "d.M.yyyy", // "1.5.2024" - German/Swiss Relaxed
  "dd-MM-yyyy", // "01-05-2024" - Dutch/Danish
  "d-M-yyyy", // "1-5-2024"
  "dd/MM/yy", // "01/05/24"
  "dd.MM.yy", // "01.05.24"
  "dd-MM-yy", // "01-05-24"
];

/**
 * Numeric patterns by resolved field order. `auto` is the historical sequence
 * and stays exactly as it was — dot dates read day-first there, so a file that
 * imports correctly today keeps doing so when a column yields no evidence.
 */
const NUMERIC_FORMATS_BY_ORDER = {
  auto: [
    "MM/dd/yyyy",
    "M/d/yyyy",
    "dd/MM/yyyy",
    "d/M/yyyy",
    "dd.MM.yyyy",
    "d.M.yyyy",
    "dd-MM-yyyy",
    "MM/dd/yy",
    "dd/MM/yy",
    "dd.MM.yy",
    "MM.dd.yy",
    "dd-MM-yy",
    "MM-dd-yy",
  ],
  DMY: [...DAY_FIRST_NUMERIC_FORMATS, ...MONTH_FIRST_NUMERIC_FORMATS],
  MDY: [...MONTH_FIRST_NUMERIC_FORMATS, ...DAY_FIRST_NUMERIC_FORMATS],
} as const;

/**
 * True when a numeric date could be read either way — both leading fields are
 * <= 12, so "03/08/2026" is 3 August or 8 March with equal justification.
 */
export function isAmbiguousNumericDate(dateStr: string): boolean {
  const match = NUMERIC_DATE_RE.exec((dateStr ?? "").trim());
  if (!match) return false;
  return Number(match[1]) <= 12 && Number(match[3]) <= 12;
}

/**
 * Decide whether a whole column of numeric dates is day-first or month-first.
 *
 * A single value carries no answer, but one "13/08/2026" anywhere in the column
 * settles every other row in it. Returns null when the column offers no
 * evidence, or contradicts itself — callers must not guess in that case.
 */
export function detectDateOrder(values: Iterable<string>): DateOrder | null {
  let dayFirst = false;
  let monthFirst = false;

  for (const value of values) {
    const match = NUMERIC_DATE_RE.exec((value ?? "").trim());
    if (!match) continue;
    const first = Number(match[1]);
    const second = Number(match[3]);
    if (first > 12 && second <= 12) dayFirst = true;
    else if (second > 12 && first <= 12) monthFirst = true;
  }

  if (dayFirst === monthFirst) return null;
  return dayFirst ? "DMY" : "MDY";
}

/**
 * Attempts to parse a date string in multiple formats using date-fns
 * @param dateStr The date string to parse
 * @param order Field order for ambiguous numeric dates, from detectDateOrder.
 *   Omit it to keep the historical month-first preference.
 * @returns A valid Date object if parsing succeeds, null if all parsing attempts fail
 */
export function tryParseDate(dateStr: string, order?: DateOrder): Date | null {
  if (!dateStr) return null;

  // Standardize the input - replace multiple spaces with single space and trim
  const cleaned = dateStr.replace(/\s+/g, " ").trim().toUpperCase();

  // First try ISO parsing since it's most common
  try {
    const isoDate = parseISO(cleaned);
    if (isValid(isoDate) && isDateInRange(isoDate)) {
      return isoDate;
    }
  } catch {}

  // Array of date format patterns to try
  const formatPatterns = [
    // Standard ISO 8601 UTC
    "yyyy-MM-dd'T'HH:mm:ss'Z'", // Added Standard ISO format
    "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", // Added Standard ISO format with milliseconds
    "yyyy-MM-dd'T'HH:mm:ss.SSSSSSXXX", // Added Standard ISO timestamp with microsecond precision and timezone offset

    // 12-hour / AM-PM Formats (e.g. Questrade exports). Only the unambiguous
    // ISO date order is listed here; slash orders (MM/dd vs dd/MM) are settled
    // by the `order` argument or an explicit import format preset.
    "yyyy-MM-dd hh:mm:ss a", // "2024-05-01 12:00:00 AM"
    "yyyy-MM-dd hh:mm a", // "2024-05-01 12:00 AM"

    // ISO and Technical Formats
    "yyyy-MM-dd", // "2024-05-01" - ISO 8601
    "yyyyMMdd", // "20240501" - Compact ISO
    "yyyy/MM/dd", // "2024/05/01" - Modified ISO
    "yyyy.MM.dd", // "2024.05.01" - Modified ISO

    // North American Banking Formats
    "MMM dd yyyy", // "MAY 01 2024" - Common in North American banks
    "MMMM dd yyyy", // "MAY 01 2024" (full month)
    "MMM-dd-yyyy", // "MAY-01-2024" - Month name with separators
    "MMMM-dd-yyyy", // "MAY-01-2024" (full month)

    // Numeric day/month orders. "05/01/2024" is 5 January or May 1st with equal
    // justification, so whichever group is tried first silently decides. When
    // the caller resolved the order from the whole column, honour it; otherwise
    // leave the historical sequence untouched.
    ...NUMERIC_FORMATS_BY_ORDER[order ?? "auto"],

    // Asian Banking Formats
    "yyyy年MM月dd日", // "2024年05月01日" - Japanese
    "yyyy년MM월dd일", // "2024년05월01일" - Korean
    "yyyy年M月d日", // "2024年5月1日" - Chinese Traditional

    // Common Text Formats
    "MMMM d, yyyy", // "May 1, 2024" - US Formal
    "MMM d, yyyy", // "May 1, 2024" - US Common
    "d MMM yyyy", // "1 May 2024" - UK Common
    "dd MMM yyyy", // "01 May 2024" - UK Formal
    "d MMMM yyyy", // "1 May 2024" - UK Extended
    "dd MMMM yyyy", // "01 May 2024" - UK Extended Formal

    // Additional Banking Formats
    "dd-MMM-yyyy", // "01-MAY-2024" - Legacy Banking
    "dd-MMM-yy", // "01-MAY-24" - Short Year (J.P. Morgan Personal Investing)
    "ddMMMyyyy", // "01MAY2024" - Swift/Wire
    "dd MMM yy", // "01 MAY 24" - Short Year
    "MMM dd, yy", // "MAY 01, 24" - US Short

    // Fiscal Year Formats
    "MMM dd FY yyyy", // "MAY 01 FY 2024"
    "dd MMM FY yyyy", // "01 MAY FY 2024"

    // Quarter Formats
    "Qn yyyy", // "Q2 2024"
    "yyyy-Qn", // "2024-Q2"
  ];

  // Try each format pattern
  for (const pattern of formatPatterns) {
    try {
      const parsedDate = parse(cleaned, pattern, new Date());
      if (isValid(parsedDate) && isDateInRange(parsedDate)) {
        return parsedDate;
      }
    } catch {}
  }

  // Try Unix timestamp (in seconds or milliseconds). Only a bare number is one:
  // parseInt would read the leading digits of "09/16/2026 AS OF 09/15/2026" as
  // 9 seconds after the epoch.
  if (/^\d+$/.test(cleaned)) {
    const num = Number(cleaned);
    const timestampDate = new Date(num > 1000000000000 ? num : num * 1000);
    if (isValid(timestampDate) && isDateInRange(timestampDate)) {
      return timestampDate;
    }
  }

  return null;
}

// Helper to check if date is within reasonable range (1900-2100)
export function isDateInRange(date: Date): boolean {
  const year = date.getFullYear();
  return year >= 1900 && year <= 2100;
}

export function formatDate(
  input: string | number | Date | null | undefined,
  formatting: Pick<FormattingApi, "formatDate" | "formatCalendarDate">,
): string {
  if (input === null || input === undefined) {
    return "-";
  }

  let date: Date | null = null;

  if (input instanceof Date) {
    date = input;
  } else if (typeof input === "string") {
    const trimmedInput = input.trim();
    if (trimmedInput === "") {
      return "-";
    }
    if (/^\d{4}-\d{2}-\d{2}$/.test(trimmedInput)) {
      try {
        return formatting.formatCalendarDate(trimmedInput);
      } catch {
        // Fall through to the existing invalid-input behavior.
      }
    }
    date = tryParseDate(input);
  } else if (typeof input === "number") {
    if (!Number.isFinite(input)) {
      logger.warn(`Invalid number input for date: ${input}`);
      return "-";
    }
    date = new Date(input);
  }

  if (date && isValid(date)) {
    return formatting.formatDate(date);
  }

  logger.warn(`Failed to format invalid date input: ${String(input)}`);

  if (typeof input === "string") {
    return input;
  }

  return "-";
}

/**
 * Formats a Date to ISO date string (YYYY-MM-DD).
 * @param date The Date object to format
 * @returns ISO date string in YYYY-MM-DD format
 */
export function formatDateISO(date: Date): string {
  return format(date, "yyyy-MM-dd");
}

/**
 * Formats a time as "h:mm a" (e.g. "12:00 AM"). Use when only the time of day
 * is meaningful and the seconds-bearing formatDateTime would be too verbose.
 */
export function formatTime(
  input: string | number | Date | null | undefined,
  formatting: Pick<FormattingApi, "formatTime">,
): string {
  if (input === null || input === undefined) return "-";
  let date: Date | null = null;
  if (input instanceof Date) date = input;
  else if (typeof input === "string") date = tryParseDate(input) ?? new Date(input);
  else if (typeof input === "number") date = Number.isFinite(input) ? new Date(input) : null;
  if (date && isValid(date)) return formatting.formatTime(date);
  return "-";
}

export function formatDistanceToNow(
  date: Date | number,
  localization: { locale: string; uiLocale: string },
  options?: Parameters<typeof formatDistanceToNowDateFns>[1],
): string {
  return formatDistanceToNowDateFns(date, {
    ...options,
    locale: dateFnsLocaleFor(localization.uiLocale),
  });
}

export const formatDateTime = (
  date: string | Date,
  formatting: Pick<FormattingApi, "formatDate" | "formatTime">,
  timezone?: string,
  options?: {
    /** Adds the weekday to `date`, for a heading over that day's rows. */
    weekday?: Intl.DateTimeFormatOptions["weekday"];
    /** Leaves seconds out of `time`, for a row whose day is shown above it. */
    omitSeconds?: boolean;
  },
) => {
  if (!date) return { date: "-", time: "-" };

  let dateObj: Date | null = null;
  if (typeof date === "string") {
    // First attempt with the robust parser
    dateObj = tryParseDate(date);
    // If it fails, try the native Date constructor which is good with ISO date-time strings
    if (!dateObj || !isValid(dateObj)) {
      dateObj = new Date(date);
    }
  } else {
    // It's already a Date object
    dateObj = date;
  }

  // Now validate the final date object
  if (!isValid(dateObj)) {
    logger.warn(`Invalid date input for formatDateTime: ${date}`);
    return { date: "-", time: "-" };
  }

  const explicitTimezone = timezone?.trim();
  const effectiveTimezone = explicitTimezone ? resolveDisplayTimezone(explicitTimezone) : undefined;

  const dateOptions: Intl.DateTimeFormatOptions = {
    ...(options?.weekday ? { weekday: options.weekday } : {}),
    year: "numeric",
    month: "short",
    day: "numeric",
    ...(effectiveTimezone ? { timeZone: effectiveTimezone } : {}),
  };

  const timeOptions: Intl.DateTimeFormatOptions = {
    hour: "numeric",
    minute: "numeric",
    ...(options?.omitSeconds ? {} : { second: "numeric" }),
    ...(effectiveTimezone ? { timeZone: effectiveTimezone } : {}),
  };
  return {
    date: formatting.formatDate(dateObj, dateOptions),
    time: formatting.formatTime(dateObj, timeOptions),
  };
};

/**
 * Whether each timezone name passed validation. A list formats every row's
 * date, and building a formatter to check the same name each time costs more
 * than the formatting itself.
 */
const timezoneValidity = new Map<string, boolean>();

export function resolveDisplayTimezone(timezone?: string | null): string {
  const candidate = timezone?.trim();
  if (candidate) {
    let isValid = timezoneValidity.get(candidate);
    if (isValid === undefined) {
      try {
        // Validate timezone string before passing it to formatters.
        new Intl.DateTimeFormat("en-US", { timeZone: candidate }).format(new Date());
        isValid = true;
      } catch {
        isValid = false;
      }
      timezoneValidity.set(candidate, isValid);
    }
    if (isValid) return candidate;
  }
  return Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/**
 * Formats a date for use with HTML datetime-local input elements.
 * Returns format: "YYYY-MM-DDTHH:mm" in local timezone.
 * @param date Date string, Date object, or undefined
 * @returns Formatted string suitable for datetime-local input, or empty string if invalid
 */
export function formatDateTimeLocal(date: Date | string | undefined): string {
  if (!date) return "";
  const value = typeof date === "string" ? new Date(date) : date;
  if (!isValid(value)) return "";
  // Format in local timezone for datetime-local input
  return format(value, "yyyy-MM-dd'T'HH:mm");
}

/**
 * Formats a date for display in the UI.
 * Returns format: "YYYY/MM/DD HH:mm" in local timezone.
 * @param date Date string, Date object, or undefined
 * @returns Formatted string for display, or empty string if invalid
 */
export function formatDateTimeDisplay(
  date: Date | string | undefined,
  formatting: Pick<FormattingApi, "formatDateTime">,
): string {
  if (!date) return "";
  const value = typeof date === "string" ? new Date(date) : date;
  if (!isValid(value)) return "";
  return formatting.formatDateTime(value, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/**
 * Normalizes a minor currency code to its major equivalent.
 * E.g., "GBp" -> "GBP", "ZAc" -> "ZAR"
 * If no normalization rule exists, returns the uppercased input.
 */
export function normalizeCurrency(currency: string | undefined): string | undefined {
  if (!currency) return currency;
  const trimmed = currency.trim();
  return getQuoteUnitCurrency(trimmed)?.major ?? trimmed.toUpperCase();
}

export function toPascalCase(input: string) {
  return input
    .split(" ")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1).toLowerCase())
    .join("");
}

/**
 * Safely divides two numbers, returning 0 if the divisor is 0.
 * @param numerator The number to be divided.
 * @param denominator The number to divide by.
 * @returns The result of the division, or 0 if the denominator is 0.
 */
export function safeDivide(numerator: number, denominator: number): number {
  if (denominator === 0) {
    return 0;
  }
  return numerator / denominator;
}

/**
 * Rounds a decimal number to a specified precision.
 * @param value The number to round
 * @param precision The number of decimal places (default: 6)
 * @returns The rounded number, or 0 if the value is not finite
 */
export function roundDecimal(value: number, precision = DECIMAL_PRECISION): number {
  if (!Number.isFinite(value)) {
    return 0;
  }
  const factor = 10 ** precision;
  return Math.round(value * factor) / factor;
}

/**
 * Parses a string or number input as a decimal with specified precision.
 * @param value The value to parse (string or number)
 * @param precision The number of decimal places (default: 6)
 * @returns The parsed and rounded number, or 0 if parsing fails
 */
export function parseDecimalInput(value: string | number, precision = DECIMAL_PRECISION): number {
  const parsed =
    typeof value === "number" ? value : typeof value === "string" ? Number.parseFloat(value) : NaN;
  return Number.isFinite(parsed) ? roundDecimal(parsed, precision) : 0;
}

/**
 * Parses a YYYY-MM-DD string as a local-timezone Date.
 * `new Date("2023-07-20")` treats date-only strings as UTC midnight, which
 * shifts the day back for users west of UTC. This avoids that by splitting
 * the components and constructing a local Date directly.
 */
export function parseLocalDate(dateStr: string): Date {
  const [datePart] = dateStr.split("T");
  const [year, month, day] = datePart.split("-").map(Number);
  return new Date(year, month - 1, day);
}

/**
 * Parses a local datetime string in format "YYYY-MM-DDTHH:mm" to a Date object.
 * @param value The datetime string to parse
 * @returns A Date object, or current date if parsing fails
 */
export function parseLocalDateTime(value: string): Date {
  if (!value) {
    return new Date();
  }

  const [datePart, timePart = ""] = value.split("T");
  const [year, month, day] = datePart.split("-").map((segment) => Number.parseInt(segment, 10));
  const [hour = 0, minute = 0] = timePart.split(":").map((segment) => Number.parseInt(segment, 10));
  const parsed = new Date(year, (month ?? 1) - 1, day ?? 1, hour, minute);
  return Number.isNaN(parsed.getTime()) ? new Date() : parsed;
}

/**
 * The current time without seconds or milliseconds, for a new activity's date:
 * the date picker edits only hours and minutes, so anything finer would be
 * saved without the user seeing or choosing it.
 */
export function currentMinute(): Date {
  // Truncate the epoch time rather than calling setSeconds(0, 0): in the
  // repeated hour after a DST change, a local-time setter can move the date
  // back an hour. Every time zone offset is a whole number of minutes.
  const now = Date.now();
  return new Date(now - (now % 60_000));
}

/**
 * Converts an unknown value to a string suitable for numeric cell display.
 * @param value The value to convert
 * @returns A string representation of the number, or empty string if invalid
 */
export function getNumericCellValue(value: unknown): string {
  if (typeof value === "number") {
    return Number.isFinite(value) ? value.toString() : "";
  }
  if (typeof value === "string") {
    return value;
  }
  return "";
}

/**
 * Normalize decimal string for storage: trim whitespace, remove trailing zeros.
 * Returns null for empty/invalid input. Used for storing numeric values as strings.
 */
export function normalizeDecimalString(value: unknown): string | null {
  if (value == null || value === "") return null;
  // Only accept string or number primitives
  if (typeof value !== "string" && typeof value !== "number") return null;
  const raw = String(value).trim();
  if (raw === "" || raw === "." || raw === "-") return null;
  const normalized = raw.toLowerCase();
  const decimalPattern = /^-?(?:\d+|\d*\.\d+)(?:e[+-]?\d+)?$/i;
  if (!decimalPattern.test(normalized)) return null;
  if (normalized.includes("e")) {
    return normalized;
  }
  const trimmed = normalized.endsWith(".") ? normalized.slice(0, -1) : normalized;
  if (trimmed.includes(".")) {
    return trimmed.replace(/\.?0+$/, "") || "0";
  }
  return trimmed;
}
