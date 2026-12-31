import {
  CalendarDate,
  CalendarDateTime,
  createCalendar,
  getLocalTimeZone,
  GregorianCalendar,
  parseDate,
  parseDateTime,
  parseTime,
  Time,
  toCalendar,
  toZoned,
  type CalendarIdentifier,
} from "@internationalized/date";
import { NumberParser } from "@internationalized/number";
import { DECIMAL_PRECISION, DISPLAY_DECIMAL_PRECISION } from "./constants";
import { getQuoteUnitCurrency, quoteCurrencies } from "./currencies";

/** Unicode bidi controls Intl or `isolateFormatting` put around formatted text. */
const BIDI_CONTROLS = /[\u061c\u200e\u200f\u2066-\u2069]/gu;

/** Formatted text without its invisible bidi marks, for code that measures or cuts it. */
export function stripBidiControls(value: string): string {
  return value.replace(BIDI_CONTROLS, "");
}

/** Max fraction digits for a standard per-unit price (prices >= 0.01). */
const STANDARD_PRICE_DECIMAL_PRECISION = 4;

export const FORMATTING_REGIONS = [
  "system",
  "CA",
  "US",
  "GB",
  "IN",
  "FR",
  "DE",
  "AT",
  "CH",
  "ES",
  "MX",
  "BR",
  "PT",
  "CN",
  "TW",
  "JP",
  "KR",
  "IT",
  "RO",
  "BG",
] as const;

export type FormattingRegionSetting = (typeof FORMATTING_REGIONS)[number];

const FORMATTING_REGION_LOCALES: Record<Exclude<FormattingRegionSetting, "system">, string> = {
  CA: "en-CA",
  US: "en-US",
  GB: "en-GB",
  IN: "en-IN",
  FR: "fr-FR",
  DE: "de-DE",
  AT: "de-AT",
  CH: "de-CH",
  ES: "es-ES",
  MX: "es-MX",
  BR: "pt-BR",
  PT: "pt-PT",
  CN: "zh-CN",
  TW: "zh-TW",
  JP: "ja-JP",
  KR: "ko-KR",
  IT: "it-IT",
  RO: "ro-RO",
  BG: "bg-BG",
};

export interface PercentFormatOptions {
  digits?: number;
  signDisplay?: "auto" | "always" | "exceptZero" | "never";
  /**
   * Writes every digit of a percentage that would otherwise be shortened (see
   * `isShortenedPercent`): for details, popovers and accessible names.
   */
  full?: boolean;
}

/** From 100,000% a percentage is written short: +219.6K%, +482.68M%. */
const COMPACT_PERCENT_MIN = 1e3;
/** From 1,000T% most languages have no larger unit: +2.33E15%. */
const SCIENTIFIC_PERCENT_MIN = 1e13;

/** Whether `formatPercent` shortens this ratio unless asked for the full percentage. */
export function isShortenedPercent(value: number | null | undefined): boolean {
  return value != null && Math.abs(value) >= COMPACT_PERCENT_MIN;
}

/** The `Intl.NumberFormat` options `formatPercent` writes a ratio with. */
export function percentNumberFormat(
  value: number,
  { digits = 2, signDisplay = "auto", full = false }: PercentFormatOptions = {},
): Intl.NumberFormatOptions {
  if (full || !isShortenedPercent(value)) {
    return {
      style: "percent",
      useGrouping: true,
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
      signDisplay,
    };
  }
  // Two decimals whatever `digits` says: a 2,500,000% axis tick is 2.5M%, not 3M%.
  return {
    style: "percent",
    notation: Math.abs(value) >= SCIENTIFIC_PERCENT_MIN ? "scientific" : "compact",
    maximumFractionDigits: 2,
    signDisplay,
  };
}

const NUMBER_FORMAT_CACHE_LIMIT = 200;
const numberFormatCache = new Map<string, Intl.NumberFormat>();
const localeNumberingSystems = new Map<string, string>();

export function getCachedNumberFormat(
  locale: string,
  options?: Intl.NumberFormatOptions,
): Intl.NumberFormat {
  let key = locale;
  if (options) {
    const entries = Object.keys(options)
      .sort()
      .map((name) => `${name}=${String(options[name as keyof Intl.NumberFormatOptions])}`);
    key = `${locale}|${entries.join("&")}`;
  }
  const cached = numberFormatCache.get(key);
  if (cached) return cached;
  if (numberFormatCache.size >= NUMBER_FORMAT_CACHE_LIMIT) {
    const oldestKey = numberFormatCache.keys().next().value;
    if (oldestKey !== undefined) numberFormatCache.delete(oldestKey);
  }
  const formatter = new Intl.NumberFormat(locale, options);
  numberFormatCache.set(key, formatter);
  return formatter;
}

function getLocaleNumberingSystem(locale: string): string {
  const cached = localeNumberingSystems.get(locale);
  if (cached) return cached;
  const numberingSystem = getCachedNumberFormat(locale).resolvedOptions().numberingSystem;
  localeNumberingSystems.set(locale, numberingSystem);
  return numberingSystem;
}

/**
 * Whether NumberFlow can draw a figure, given the text Intl writes for it. It can't
 * draw scientific notation, leaves out digits that aren't 0-9 (ar-EG), and lays its
 * parts out left to right, which reverses a figure with an Arabic unit.
 */
export function canAnimateNumber(
  locale: string,
  format: Pick<Intl.NumberFormatOptions, "notation">,
  text: string,
): boolean {
  return (
    format.notation !== "scientific" &&
    format.notation !== "engineering" &&
    getLocaleNumberingSystem(locale) === "latn" &&
    !/\p{Script=Arabic}/u.test(text)
  );
}

export type NumberDisplayOptions = Pick<
  Intl.NumberFormatOptions,
  | "style"
  | "notation"
  | "currency"
  | "currencyDisplay"
  | "minimumFractionDigits"
  | "maximumFractionDigits"
  | "minimumSignificantDigits"
  | "maximumSignificantDigits"
  | "signDisplay"
  | "useGrouping"
>;

export type DecimalAmountOptions = Pick<
  NumberDisplayOptions,
  "minimumFractionDigits" | "maximumFractionDigits"
>;

export type DateDisplayOptions = Pick<
  Intl.DateTimeFormatOptions,
  | "dateStyle"
  | "timeStyle"
  | "year"
  | "month"
  | "day"
  | "weekday"
  | "hour"
  | "minute"
  | "second"
  | "hour12"
  | "hourCycle"
  | "timeZoneName"
  | "timeZone"
  | "calendar"
>;

export interface CalendarDateParts {
  year: number;
  month: number;
  day: number;
}

export type CalendarDateValue = string | CalendarDate | CalendarDateParts;

export interface CalendarDateTimeParts extends CalendarDateParts {
  hour: number;
  minute: number;
  second?: number;
  millisecond?: number;
}

export interface TimeParts {
  hour: number;
  minute: number;
  second?: number;
  millisecond?: number;
}

export type CalendarDateTimeValue = string | CalendarDateTime | CalendarDateTimeParts;
export type TimeValue = string | Time | TimeParts;

export function calendarDateFromLocalDate(value: Date): CalendarDateParts {
  return { year: value.getFullYear(), month: value.getMonth() + 1, day: value.getDate() };
}

export function calendarDateTimeFromLocalDate(value: Date): CalendarDateTimeParts {
  return {
    ...calendarDateFromLocalDate(value),
    hour: value.getHours(),
    minute: value.getMinutes(),
    second: value.getSeconds(),
    millisecond: value.getMilliseconds(),
  };
}

export function timeFromLocalDate(value: Date): TimeParts {
  return {
    hour: value.getHours(),
    minute: value.getMinutes(),
    second: value.getSeconds(),
    millisecond: value.getMilliseconds(),
  };
}

export function parseDateTimeInTimezone(value: string, timezone?: string): Date | undefined {
  const normalized = value.trim().replace(" ", "T");
  if (!normalized) return undefined;

  if (/(?:Z|[+-]\d{2}:?\d{2})$/i.test(normalized)) {
    const instant = new Date(normalized);
    return Number.isFinite(instant.getTime()) ? instant : undefined;
  }

  try {
    return toZoned(parseDateTime(normalized), timezone || getLocalTimeZone()).toDate();
  } catch {
    return undefined;
  }
}

export interface FormattingApi {
  locale: string;
  timezone?: string;
  decimalSeparator: string;
  groupSeparator: string;
  formatAmount: (
    value: number | string | null | undefined,
    currency: string,
    displayCurrency?: boolean,
  ) => string;
  formatCompactAmount: (
    value: number | string | null | undefined,
    currency: string,
    displayCurrency?: boolean,
    /** "narrowSymbol" drops locale disambiguation (US$ -> $) for single-currency views. */
    currencyDisplay?: "symbol" | "narrowSymbol",
  ) => string;
  formatPrice: (
    value: number | string | null | undefined,
    currency: string,
    displayCurrency?: boolean,
  ) => string;
  formatRoundedAmount: (value: number | string | null | undefined, currency: string) => string;
  /** Format a decimal in the currency's locale, without a currency symbol. */
  formatDecimalAmount: (
    value: number | string,
    currency: string,
    options?: DecimalAmountOptions,
  ) => string;
  formatCurrencySymbol: (currency: string) => string;
  currencyFractionDigits: (currency: string) => number;
  /** The locale amounts in `currency` are formatted with. */
  currencyLocale: (currency: string) => string;
  formatPercent: (value: number | null | undefined, options?: PercentFormatOptions) => string;
  formatQuantity: (value: number | string | null | undefined) => string;
  formatDecimal: (value: number | string, options?: NumberDisplayOptions) => string;
  formatDate: (value: Date | string | number, options?: DateDisplayOptions) => string;
  formatCalendarDate: (value: CalendarDateValue, options?: DateDisplayOptions) => string;
  formatCalendarDateRange: (
    start: CalendarDateValue,
    end: CalendarDateValue,
    options?: DateDisplayOptions,
  ) => string;
  formatCalendarDateTime: (value: CalendarDateTimeValue, options?: DateDisplayOptions) => string;
  formatTimeOfDay: (value: TimeValue, options?: DateDisplayOptions) => string;
  formatTime: (value: Date | string | number, options?: DateDisplayOptions) => string;
  formatDateTime: (value: Date | string | number, options?: DateDisplayOptions) => string;
  parseNumber: (value: string) => number | undefined;
  parseDate: (value: string) => Date | undefined;
}

export type AmountFormatting = Pick<
  FormattingApi,
  | "formatAmount"
  | "formatCompactAmount"
  | "formatPrice"
  | "formatRoundedAmount"
  | "formatDecimalAmount"
  | "formatCurrencySymbol"
  | "currencyFractionDigits"
  | "currencyLocale"
>;

/** Formatting regions for amounts in specific currencies, keyed by currency code. */
export type CurrencyFormattingRegions = Readonly<Record<string, string>>;

export type NumberFormatting = Pick<
  FormattingApi,
  | "decimalSeparator"
  | "groupSeparator"
  | "formatPercent"
  | "formatQuantity"
  | "formatDecimal"
  | "parseNumber"
>;

export type DateFormatting = Pick<
  FormattingApi,
  | "formatDate"
  | "formatCalendarDate"
  | "formatCalendarDateRange"
  | "formatCalendarDateTime"
  | "formatTimeOfDay"
  | "formatTime"
  | "formatDateTime"
  | "parseDate"
>;

/**
 * The host reports its locale; it is not a user setting, so an unusable one (POSIX
 * `C`/`POSIX`, or a tag Intl has no data for) falls through to the next reported
 * locale and finally to Intl's own default instead of failing startup.
 */
function resolveSystemFormattingLocale(): string {
  const reported =
    typeof navigator !== "undefined" ? [...(navigator.languages ?? []), navigator.language] : [];
  for (const tag of reported) {
    if (!tag) continue;
    try {
      const [supported] = Intl.NumberFormat.supportedLocalesOf(tag);
      if (supported) return supported;
    } catch {
      // Not a BCP 47 tag, e.g. "C" from LC_ALL=C.UTF-8.
    }
  }
  return new Intl.NumberFormat().resolvedOptions().locale;
}

export function resolveFormattingLocale(
  setting: string | null | undefined,
  /** @deprecated UI language no longer affects formatting. */
  _uiLocale?: string | null,
): string {
  if (!setting) {
    throw new Error("A formatting locale is required");
  }
  if (setting === "system") {
    return resolveSystemFormattingLocale();
  }
  try {
    const region = setting.toUpperCase() as Exclude<FormattingRegionSetting, "system">;
    if (/^[A-Z]{2}$/.test(setting)) {
      const locale = FORMATTING_REGION_LOCALES[region];
      if (!locale) throw new Error(`Unsupported formatting region: ${setting}`);
      return locale;
    }
    return Intl.getCanonicalLocales(setting)[0]!;
  } catch {
    throw new Error(`Invalid formatting locale: ${setting}`);
  }
}

interface PreparedFormatters {
  decimal: Pick<Intl.NumberFormat, "format">;
  amount: Pick<Intl.NumberFormat, "format">;
  quantity: Pick<Intl.NumberFormat, "format">;
  date: { format(value: Date): string };
  calendarDate: { format(value: Date): string };
  calendarDateTime: { format(value: Date): string };
  timeOfDay: { format(value: Date): string };
  time: { format(value: Date): string };
  dateTime: { format(value: Date): string };
}

type PreparedAmountFormatters = Pick<PreparedFormatters, "decimal" | "amount">;
type PreparedNumberFormatters = Pick<PreparedFormatters, "decimal" | "quantity">;
type PreparedDateFormatters = Pick<
  PreparedFormatters,
  "date" | "calendarDate" | "calendarDateTime" | "timeOfDay" | "time" | "dateTime"
>;

interface LocaleNumberSymbols {
  decimal?: string;
  group?: string;
  currencyGroup?: string;
  integerFormatter: Intl.NumberFormat;
  numberingSystem: string;
}

const localeNumberSymbols = new Map<string, LocaleNumberSymbols>();

// Parsing runs on every keystroke; building these formatters dominated its cost.
function getLocaleNumberSymbols(locale: string): LocaleNumberSymbols {
  const cached = localeNumberSymbols.get(locale);
  if (cached) return cached;

  const parts = new Intl.NumberFormat(locale).formatToParts(12345.6);
  const integerFormatter = new Intl.NumberFormat(locale, {
    useGrouping: true,
    maximumFractionDigits: 0,
  });
  const symbols = {
    decimal: parts.find((part) => part.type === "decimal")?.value,
    group: parts.find((part) => part.type === "group")?.value,
    currencyGroup: new Intl.NumberFormat(locale, { style: "currency", currency: "EUR" })
      .formatToParts(12345.6)
      .find((part) => part.type === "group")?.value,
    integerFormatter,
    numberingSystem: integerFormatter.resolvedOptions().numberingSystem,
  };
  localeNumberSymbols.set(locale, symbols);
  return symbols;
}

function separators(locale: string) {
  const { decimal, group } = getLocaleNumberSymbols(locale);
  return { decimal: decimal ?? ".", group: group ?? "," };
}

const currencyAffixMatchers = new Map<string, { prefix: RegExp; suffix: RegExp }>();

function normalizeCurrencyAffix(value: string): string {
  return value.normalize("NFKC").replace(BIDI_CONTROLS, "").trim();
}

function getCurrencyAffixMatchers(locale: string): { prefix: RegExp; suffix: RegExp } {
  const cached = currencyAffixMatchers.get(locale);
  if (cached) return cached;

  const affixes = new Set<string>();
  for (const currency of quoteCurrencies) {
    affixes.add(currency.value);
    const quoteUnit = getQuoteUnitCurrency(currency.value);
    if (quoteUnit) {
      affixes.add(quoteUnit.symbol);
      continue;
    }

    const symbol = new Intl.NumberFormat(locale, {
      style: "currency",
      currency: currency.value,
    })
      .formatToParts(0)
      .find((part) => part.type === "currency")?.value;
    if (symbol) affixes.add(symbol);
  }

  const alternatives = Array.from(affixes, normalizeCurrencyAffix)
    .filter(Boolean)
    .sort((left, right) => right.length - left.length)
    .map((affix) => affix.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    .join("|");
  const affix = `(?:${alternatives})`;
  const matchers = {
    prefix: new RegExp(`^([+\\-−]?)\\s*${affix}\\s*`, "u"),
    suffix: new RegExp(`\\s*${affix}\\s*$`, "u"),
  };
  currencyAffixMatchers.set(locale, matchers);
  return matchers;
}

interface FinancialNumberInput {
  value: string;
  hasCurrencyAffix: boolean;
}

function stripFinancialAffixes(value: string, locale: string): FinancialNumberInput | null {
  const affixMatchers = getCurrencyAffixMatchers(locale);
  let result = value.replace(affixMatchers.prefix, "$1").replace(affixMatchers.suffix, "").trim();
  // A pasted machine-formatted value may carry a currency symbol from a
  // different locale (for example "$1,234.56" in a French locale).
  result = result
    .replace(/^([+\-−]?)\s*\p{Sc}\s*/u, "$1")
    .replace(/\s*\p{Sc}\s*$/u, "")
    .trim();
  // Some supported digits (for example hanidec 一) are Unicode letters. Check
  // their numeric equivalents, but retain the source digits for separator rules
  // and currency-affix detection below.
  if (/\p{L}|\p{Sc}/u.test(normalizeLocalizedDigits(result, locale))) return null;
  const hasCurrencyAffix = result !== value.trim();
  // In locales such as ar-EG, the parser reads a bare "+" as Arabic notation and
  // then treats Latin "." and "," as Arabic separator aliases.
  result = result.replace(/^−/, "-").replace(/^\+(?=\d|\.\d)/, "");
  return result ? { value: result, hasCurrencyAffix } : null;
}

function hasValidGrouping(value: string, locale: string, parsed: number): boolean {
  const { decimal, group, integerFormatter } = getLocaleNumberSymbols(locale);
  if (!group) return true;

  const normalized = /\s/u.test(group) ? value.replace(/[\s\u00a0\u202f]/gu, group) : value;
  const [integer = "", ...fractions] = decimal ? normalized.split(decimal) : [normalized];
  if (fractions.length > 1 || fractions.some((fraction) => fraction.includes(group))) return false;
  if (!integer.includes(group)) return true;

  const actualGroups = integer.replace(/^[+-]/, "").split(group);
  if (actualGroups.some((part) => part.length === 0)) return false;
  const expectedGroups = integerFormatter
    .formatToParts(Math.trunc(Math.abs(parsed)))
    .filter((part) => part.type === "integer")
    .map((part) => Array.from(part.value).length);
  return (
    actualGroups.length === expectedGroups.length &&
    actualGroups.every((part, index) => Array.from(part).length === expectedGroups[index])
  );
}

const INVARIANT_NUMBER_PATTERN =
  /^[+-]?(?:(?:[1-9]\d{0,2}(?:,\d{3})+|\d+)(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/;

function normalizeCurrencyGrouping(input: FinancialNumberInput, locale: string): string {
  const { hasCurrencyAffix } = input;
  const { decimal, group } = separators(locale);
  // Apostrophe grouping (de-CH, de-LI…) is ' or ’ depending on the engine's locale data.
  const value = group === "'" || group === "’" ? input.value.replace(/['’]/g, group) : input.value;
  // A currency affix or localized decimal mark disambiguates the input.
  // In de-AT, currency amounts group with dots while decimals group with spaces.
  if (!hasCurrencyAffix && !value.includes(decimal)) return value;
  const { currencyGroup } = getLocaleNumberSymbols(locale);
  return currencyGroup && currencyGroup !== group ? value.replaceAll(currencyGroup, group) : value;
}

// Locales such as ar-EG default to non-Latin digits but also accept Latin ones,
// whose separators differ, so Latin-digit text is checked against Latin grouping.
// Other numbering systems keep the locale, whose parser accepts separator aliases.
function numberingSystemLocale(value: string, locale: string, parser: NumberParser): string {
  if (getLocaleNumberSymbols(locale).numberingSystem === "latn") return locale;
  if (parser.getNumberingSystem(value) !== "latn") return locale;
  return new Intl.Locale(locale, { numberingSystem: "latn" }).toString();
}

function parsePreparedNumber(
  input: FinancialNumberInput,
  locale: string,
  parser: NumberParser,
): number | undefined {
  const decimal = parsePreparedDecimalString(input, locale, parser);
  return decimal === undefined ? undefined : Number(decimal);
}

function normalizeInvariantNumberString(value: string): string {
  const normalized = value.replaceAll(",", "").replace(/^\+/, "").replace("E", "e");
  return normalized.endsWith(".") ? normalized.slice(0, -1) : normalized;
}

function localizedNumberToInvariant(value: string, locale: string): string | undefined {
  const { decimal, group } = separators(locale);
  let normalized = normalizeLocalizedDigits(value, locale);
  if (/\s/u.test(group)) {
    normalized = normalized.replace(/[\s\u00a0\u202f]/gu, group);
  }
  normalized = normalized.replaceAll(group, "");
  if (decimal !== ".") normalized = normalized.replace(decimal, ".");
  normalized = normalizeInvariantNumberString(normalized);
  return INVARIANT_NUMBER_PATTERN.test(normalized) ? normalized : undefined;
}

function parsePreparedDecimalString(
  input: FinancialNumberInput,
  locale: string,
  parser: NumberParser,
): string | undefined {
  const { value } = input;
  const localizedValue = normalizeCurrencyGrouping(input, locale);
  const localized = parser.parse(localizedValue);
  const valueLocale = numberingSystemLocale(localizedValue, locale, parser);
  if (Number.isFinite(localized) && hasValidGrouping(localizedValue, valueLocale, localized)) {
    let decimal = localizedNumberToInvariant(localizedValue, valueLocale);
    if (decimal === undefined) {
      // Canonical native separators can also be pasted into a Latin region.
      const digitLocale = new Intl.Locale(locale, {
        numberingSystem: parser.getNumberingSystem(localizedValue),
      }).toString();
      if (hasValidGrouping(localizedValue, digitLocale, localized)) {
        decimal = localizedNumberToInvariant(localizedValue, digitLocale);
      }
    }
    // NumberParser accepts additional keyboard aliases and whitespace. Only
    // accept them when the exact decimal conversion has the same meaning.
    return decimal !== undefined && Number(decimal) === localized ? decimal : undefined;
  }
  if (!INVARIANT_NUMBER_PATTERN.test(value)) return undefined;
  const decimal = normalizeInvariantNumberString(value);
  return Number.isFinite(Number(decimal)) ? decimal : undefined;
}

/** Translate canonical decimal text without applying display precision limits. */
export function localizeDecimalString(value: string, numbers: NumberFormatting): string {
  // JavaScript serializes small quantities in scientific notation. Expand the
  // exponent as text so clipboard/editor values remain parseable and exact.
  // Three exponent digits cover every finite JS number and bound expansion.
  const scientific = /^([+-]?)(\d+)(?:\.(\d*))?[eE]([+-]?\d{1,3})$/.exec(value);
  if (scientific) {
    const [, sign = "", integer = "", fraction = "", exponent = "0"] = scientific;
    const digits = integer + fraction;
    const point = integer.length + Number(exponent);
    value =
      sign +
      (point <= 0
        ? `0.${"0".repeat(-point)}${digits}`
        : point >= digits.length
          ? digits + "0".repeat(point - digits.length)
          : `${digits.slice(0, point)}.${digits.slice(point)}`);
  }
  return value.replace(/[0-9.]/g, (character) =>
    character === "."
      ? numbers.decimalSeparator
      : stripBidiControls(
          numbers.formatDecimal(Number(character), {
            useGrouping: false,
            maximumFractionDigits: 0,
          }),
        ),
  );
}

export function parseLocalizedNumber(value: string, locale: string): number | undefined {
  const resolvedLocale = locale && locale !== "system" ? locale : resolveFormattingLocale(locale);
  const input = stripFinancialAffixes(
    value.normalize("NFKC").trim().replace(BIDI_CONTROLS, ""),
    resolvedLocale,
  );
  if (!input) return undefined;
  const parser = new NumberParser(resolvedLocale, { style: "decimal" });
  return parsePreparedNumber(input, resolvedLocale, parser);
}

export function parseLocalizedDecimalString(value: string, locale: string): string | undefined {
  const resolvedLocale = locale && locale !== "system" ? locale : resolveFormattingLocale(locale);
  const input = stripFinancialAffixes(
    value.normalize("NFKC").trim().replace(BIDI_CONTROLS, ""),
    resolvedLocale,
  );
  if (!input) return undefined;
  const parser = new NumberParser(resolvedLocale, { style: "decimal" });
  return parsePreparedDecimalString(input, resolvedLocale, parser);
}

const localizedMonths = new Map<string, Map<string, number>>();
const localizedNumberParsers = new Map<string, NumberParser>();

export function normalizeLocalizedDigits(value: string, locale: string): string {
  let parser = localizedNumberParsers.get(locale);
  if (!parser) {
    parser = new NumberParser(locale, { style: "decimal" });
    localizedNumberParsers.set(locale, parser);
  }
  return Array.from(value, (character) => {
    const parsed = parser.parse(character);
    return Number.isInteger(parsed) && parsed >= 0 && parsed <= 9 ? String(parsed) : character;
  }).join("");
}

function dateFromLocalizedFields(
  year: number,
  month: number,
  day: number,
  locale: string,
): Date | undefined {
  try {
    const calendarName = new Intl.DateTimeFormat(locale).resolvedOptions()
      .calendar as CalendarIdentifier;
    const calendar = createCalendar(calendarName);
    const localized = new CalendarDate(calendar, year, month, day);
    if (localized.year !== year || localized.month !== month || localized.day !== day) {
      return undefined;
    }
    const gregorian = toCalendar(localized, new GregorianCalendar());
    const result = new Date(gregorian.year, gregorian.month - 1, gregorian.day);
    return result.getFullYear() === gregorian.year &&
      result.getMonth() === gregorian.month - 1 &&
      result.getDate() === gregorian.day
      ? result
      : undefined;
  } catch {
    return undefined;
  }
}

function normalizedDateTokens(value: string, locale: string): string[] {
  return value
    .normalize("NFKC")
    .toLocaleLowerCase(locale)
    .replace(/[\p{P}\p{Z}]+/gu, " ")
    .trim()
    .split(/\s+/u)
    .filter(Boolean);
}

function monthTokens(locale: string): Map<string, number> {
  const cached = localizedMonths.get(locale);
  if (cached) return cached;

  const tokens = new Map<string, number>();
  const formatters = [
    new Intl.DateTimeFormat(locale, { month: "long", timeZone: "UTC" }),
    new Intl.DateTimeFormat(locale, { month: "short", timeZone: "UTC" }),
  ];
  const numericFormatter = new Intl.DateTimeFormat(locale, {
    month: "numeric",
    timeZone: "UTC",
  });
  const start = Date.UTC(2020, 0, 1);
  const end = Date.UTC(2024, 0, 1);
  for (let timestamp = start; timestamp < end; timestamp += 7 * 24 * 60 * 60 * 1000) {
    const date = new Date(timestamp);
    const numericMonth = numericFormatter
      .formatToParts(date)
      .find((part) => part.type === "month")?.value;
    const month = Number(/\d+/u.exec(normalizeLocalizedDigits(numericMonth ?? "", locale))?.[0]);
    if (!Number.isInteger(month) || month < 1) continue;
    for (const formatter of formatters) {
      // Keep adjacent locale literals such as Japanese `月`. The bare `month`
      // part is only `7` in ja-JP, which would otherwise make an unrelated day
      // token such as the `3` in "Jul 3, 2026" look like March.
      const name = formatter.format(date);
      if (!name) continue;
      for (const token of normalizedDateTokens(name, locale)) tokens.set(token, month);
    }
  }
  localizedMonths.set(locale, tokens);
  return tokens;
}

function parseNamedMonthDate(value: string, locale: string): Date | undefined {
  const tokens = normalizedDateTokens(value, locale);
  const months = monthTokens(locale);
  const month = tokens
    .map((token) => months.get(token))
    .find((candidate) => candidate !== undefined);
  if (!month) return undefined;

  const numbers = normalizeLocalizedDigits(value, locale).match(/\d+/g)?.map(Number);
  if (numbers?.length !== 2) return undefined;
  const year = numbers.find((candidate) => candidate >= 100);
  const day = numbers.find((candidate) => candidate !== year && candidate >= 1 && candidate <= 31);
  if (!year || !day) return undefined;

  return dateFromLocalizedFields(year, month, day, locale);
}

export function parseLocalizedDate(value: string, locale: string): Date | undefined {
  const resolvedLocale = locale && locale !== "system" ? locale : resolveFormattingLocale(locale);
  const text = normalizeLocalizedDigits(
    value.normalize("NFKC").trim().replace(BIDI_CONTROLS, ""),
    resolvedLocale,
  );
  if (
    /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d{1,3})?)?(?:Z|[+-]\d{2}:?\d{2})?$/.test(text)
  ) {
    const result = new Date(text);
    return Number.isFinite(result.getTime()) ? result : undefined;
  }
  const isoDate = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (isoDate) {
    const [, yearText, monthText, dayText] = isoDate;
    const year = Number(yearText);
    const month = Number(monthText);
    const day = Number(dayText);
    const result = new Date(year, month - 1, day);
    return result.getFullYear() === year &&
      result.getMonth() === month - 1 &&
      result.getDate() === day
      ? result
      : undefined;
  }
  const yearFirstDate = /^(\d{4})([-/])(\d{1,2})\2(\d{1,2})$/.exec(text);
  const calendar = new Intl.DateTimeFormat(resolvedLocale).resolvedOptions().calendar;
  if (yearFirstDate && calendar === "gregory") {
    const [, yearText, , monthText, dayText] = yearFirstDate;
    const year = Number(yearText);
    const month = Number(monthText);
    const day = Number(dayText);
    const result = new Date(year, month - 1, day);
    return result.getFullYear() === year &&
      result.getMonth() === month - 1 &&
      result.getDate() === day
      ? result
      : undefined;
  }
  const numbers = text.match(/\d+/g)?.map(Number);
  if (numbers?.length !== 3) {
    const localized = parseNamedMonthDate(text, resolvedLocale);
    if (localized) return localized;
    const result = new Date(text);
    return Number.isFinite(result.getTime()) ? result : undefined;
  }
  const order = new Intl.DateTimeFormat(resolvedLocale, {
    year: "numeric",
    month: "numeric",
    day: "numeric",
  })
    .formatToParts(new Date(2006, 10, 22))
    .filter((part) => part.type === "year" || part.type === "month" || part.type === "day")
    .map((part) => part.type as "year" | "month" | "day");
  const fields = Object.fromEntries(order.map((key, index) => [key, numbers[index]])) as Record<
    string,
    number
  >;
  return dateFromLocalizedFields(fields.year, fields.month, fields.day, resolvedLocale);
}

function toDate(value: Date | string | number): Date | null {
  const date = value instanceof Date ? value : new Date(value);
  return Number.isFinite(date.getTime()) ? date : null;
}

function toCalendarDate(value: CalendarDateValue): CalendarDate | null {
  try {
    if (typeof value === "string") {
      return /^\d{4}-\d{2}-\d{2}$/.test(value) ? parseDate(value) : null;
    }
    if (value instanceof CalendarDate) return value;
    const date = new CalendarDate(value.year, value.month, value.day);
    return date.year === value.year && date.month === value.month && date.day === value.day
      ? date
      : null;
  } catch {
    return null;
  }
}

function toCalendarDateTime(value: CalendarDateTimeValue): CalendarDateTime | null {
  try {
    if (typeof value === "string") return parseDateTime(value);
    if (value instanceof CalendarDateTime) return value;
    return new CalendarDateTime(
      value.year,
      value.month,
      value.day,
      value.hour,
      value.minute,
      value.second ?? 0,
      value.millisecond ?? 0,
    );
  } catch {
    return null;
  }
}

function toTime(value: TimeValue): Time | null {
  try {
    if (typeof value === "string") return parseTime(value);
    if (value instanceof Time) return value;
    return new Time(value.hour, value.minute, value.second ?? 0, value.millisecond ?? 0);
  } catch {
    return null;
  }
}

function numeric(value: number | string | null | undefined) {
  if (value == null || value === "") return null;
  const result = typeof value === "number" ? value : Number(value);
  return Number.isFinite(result) ? result : null;
}

function createLocaleAmountFormatting(
  locale: string,
  prepared?: PreparedAmountFormatters,
): AmountFormatting {
  const resolvedLocale = resolveFormattingLocale(locale);
  const decimalFormatter =
    prepared?.decimal ?? new Intl.NumberFormat(resolvedLocale, { useGrouping: true });
  const amountFormatter =
    prepared?.amount ??
    new Intl.NumberFormat(resolvedLocale, {
      useGrouping: true,
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    });
  const roundedDecimalFormatter = new Intl.NumberFormat(resolvedLocale, {
    useGrouping: true,
    maximumFractionDigits: 0,
  });
  const currencyFormatters = new Map<string, Intl.NumberFormat>();
  const roundedCurrencyFormatters = new Map<string, Intl.NumberFormat>();
  const currencySymbols = new Map<string, string>();
  const currencyFractionDigitsCache = new Map<string, number>();
  const amountDecimalFormatters = new Map<string, Pick<Intl.NumberFormat, "format">>([
    ["2:2", amountFormatter],
    [":0", roundedDecimalFormatter],
  ]);
  const compactFormatters = new Map<string, Intl.NumberFormat>();
  const priceDecimalFormatters = new Map<number, Intl.NumberFormat>();
  const priceCurrencyFormatters = new Map<string, Intl.NumberFormat>();
  const getCurrencyFractionDigits = (currency: string) => {
    const normalizedCurrency = currency?.toUpperCase?.() || "USD";
    const cached = currencyFractionDigitsCache.get(normalizedCurrency);
    if (cached !== undefined) return cached;
    try {
      const digits =
        new Intl.NumberFormat(resolvedLocale, {
          style: "currency",
          currency: normalizedCurrency,
        }).resolvedOptions().maximumFractionDigits ?? 2;
      currencyFractionDigitsCache.set(normalizedCurrency, digits);
      return digits;
    } catch {
      return 2;
    }
  };
  const amountDecimalFormatter = (options: DecimalAmountOptions = {}) => {
    const { minimumFractionDigits, maximumFractionDigits } = options;
    if (minimumFractionDigits === undefined && maximumFractionDigits === undefined) {
      return decimalFormatter;
    }
    const key = `${minimumFractionDigits ?? ""}:${maximumFractionDigits ?? ""}`;
    let formatter = amountDecimalFormatters.get(key);
    if (!formatter) {
      formatter = new Intl.NumberFormat(resolvedLocale, { ...options, useGrouping: true });
      amountDecimalFormatters.set(key, formatter);
    }
    return formatter;
  };
  const priceDecimalFormatter = (maximumFractionDigits: number) => {
    let formatter = priceDecimalFormatters.get(maximumFractionDigits);
    if (!formatter) {
      formatter = new Intl.NumberFormat(resolvedLocale, {
        useGrouping: true,
        minimumFractionDigits: DISPLAY_DECIMAL_PRECISION,
        maximumFractionDigits,
      });
      priceDecimalFormatters.set(maximumFractionDigits, formatter);
    }
    return formatter;
  };
  const compactDecimalFormatter = (maximumFractionDigits: number) => {
    const key = `decimal:${maximumFractionDigits}`;
    let formatter = compactFormatters.get(key);
    if (!formatter) {
      formatter = new Intl.NumberFormat(resolvedLocale, {
        notation: "compact",
        maximumFractionDigits,
      });
      compactFormatters.set(key, formatter);
    }
    return formatter;
  };

  const formatAmount: AmountFormatting["formatAmount"] = (
    value,
    currency,
    displayCurrency = true,
  ) => {
    const amount = numeric(value);
    if (amount == null) return "-";
    const quoteUnit = getQuoteUnitCurrency(currency);
    if (quoteUnit) {
      const displayed = Math.abs(amount) < 0.005 ? 0 : amount;
      const result = amountFormatter.format(displayed);
      return displayCurrency ? `${result}${quoteUnit.symbol}` : result;
    }
    const normalizedCurrency = currency?.toUpperCase?.() || "USD";
    const fractionDigits = getCurrencyFractionDigits(normalizedCurrency);
    const zeroThreshold = 0.5 * 10 ** -fractionDigits;
    const displayed = Math.abs(amount) < zeroThreshold ? 0 : amount;
    try {
      if (!displayCurrency) {
        return amountDecimalFormatter({
          minimumFractionDigits: fractionDigits,
          maximumFractionDigits: fractionDigits,
        }).format(displayed);
      }
      let formatter = currencyFormatters.get(normalizedCurrency);
      if (!formatter) {
        formatter = new Intl.NumberFormat(resolvedLocale, {
          useGrouping: true,
          style: "currency",
          currency: normalizedCurrency,
          minimumFractionDigits: fractionDigits,
          maximumFractionDigits: fractionDigits,
        });
        currencyFormatters.set(normalizedCurrency, formatter);
      }
      return formatter.format(displayed);
    } catch {
      const result = amountFormatter.format(displayed);
      return displayCurrency ? `${result} ${currency}` : result;
    }
  };

  return {
    formatAmount,
    formatDecimalAmount(value, _currency, options) {
      return amountDecimalFormatter(options).format(value as number);
    },
    formatRoundedAmount(value, currency) {
      const amount = numeric(value);
      if (amount == null) return "-";
      const quoteUnit = getQuoteUnitCurrency(currency);
      if (quoteUnit) return `${roundedDecimalFormatter.format(amount)}${quoteUnit.symbol}`;
      const normalizedCurrency = currency?.toUpperCase?.() || "USD";
      try {
        let formatter = roundedCurrencyFormatters.get(normalizedCurrency);
        if (!formatter) {
          formatter = new Intl.NumberFormat(resolvedLocale, {
            useGrouping: true,
            style: "currency",
            currency: normalizedCurrency,
            maximumFractionDigits: 0,
          });
          roundedCurrencyFormatters.set(normalizedCurrency, formatter);
        }
        return formatter.format(amount);
      } catch {
        return decimalFormatter.format(Math.round(amount));
      }
    },
    formatCurrencySymbol(currency) {
      const quoteUnit = getQuoteUnitCurrency(currency);
      if (quoteUnit) return quoteUnit.symbol;
      const normalizedCurrency = currency?.toUpperCase?.() || "USD";
      const cached = currencySymbols.get(normalizedCurrency);
      if (cached) return cached;
      try {
        const symbol =
          new Intl.NumberFormat(resolvedLocale, {
            style: "currency",
            currency: normalizedCurrency,
          })
            .formatToParts(0)
            .find((part) => part.type === "currency")?.value ?? normalizedCurrency;
        currencySymbols.set(normalizedCurrency, symbol);
        return symbol;
      } catch {
        return normalizedCurrency;
      }
    },
    currencyFractionDigits(currency) {
      return getCurrencyFractionDigits(currency);
    },
    currencyLocale() {
      return resolvedLocale;
    },
    formatCompactAmount(value, currency, displayCurrency = true, currencyDisplay = "symbol") {
      const amount = numeric(value);
      if (amount == null) return "-";
      const max =
        Math.abs(amount) >= 1_000_000
          ? 2
          : Math.abs(amount) >= 100_000
            ? 0
            : Math.abs(amount) >= 1_000
              ? 1
              : 0;
      if (!displayCurrency) return compactDecimalFormatter(max).format(amount);
      const quoteUnit = getQuoteUnitCurrency(currency);
      if (quoteUnit) return `${compactDecimalFormatter(max).format(amount)}${quoteUnit.symbol}`;
      try {
        const normalizedCurrency = currency?.toUpperCase?.() || "USD";
        const key = `${normalizedCurrency}:${max}:${currencyDisplay}`;
        let formatter = compactFormatters.get(key);
        if (!formatter) {
          formatter = new Intl.NumberFormat(resolvedLocale, {
            style: "currency",
            currency: normalizedCurrency,
            currencyDisplay,
            notation: "compact",
            maximumFractionDigits: max,
          });
          compactFormatters.set(key, formatter);
        }
        return formatter.format(amount);
      } catch {
        return `${compactDecimalFormatter(max).format(amount)} ${currency}`;
      }
    },
    formatPrice(value, currency, displayCurrency = true) {
      const amount = numeric(value);
      if (amount == null) return "-";
      const displayed = Math.abs(amount) < 0.000000005 ? 0 : amount;
      const maximumFractionDigits =
        displayed !== 0 && Math.abs(displayed) < 0.01
          ? DECIMAL_PRECISION
          : STANDARD_PRICE_DECIMAL_PRECISION;
      const quoteUnit = getQuoteUnitCurrency(currency);
      if (quoteUnit) {
        const result = priceDecimalFormatter(maximumFractionDigits).format(displayed);
        return displayCurrency ? `${result}${quoteUnit.symbol}` : result;
      }
      if (!displayCurrency) return priceDecimalFormatter(maximumFractionDigits).format(displayed);
      try {
        const normalizedCurrency = currency?.toUpperCase?.() || "USD";
        const key = `${normalizedCurrency}:${maximumFractionDigits}`;
        let formatter = priceCurrencyFormatters.get(key);
        if (!formatter) {
          formatter = new Intl.NumberFormat(resolvedLocale, {
            useGrouping: true,
            style: "currency",
            currency: normalizedCurrency,
            minimumFractionDigits: DISPLAY_DECIMAL_PRECISION,
            maximumFractionDigits,
          });
          priceCurrencyFormatters.set(key, formatter);
        }
        return formatter.format(displayed);
      } catch {
        return priceDecimalFormatter(maximumFractionDigits).format(displayed);
      }
    },
  };
}

/** Quote units such as GBp follow the region of their major currency. */
function currencyFormattingKey(currency: string): string {
  return getQuoteUnitCurrency(currency)?.major ?? currency?.toUpperCase?.() ?? "";
}

const RIGHT_TO_LEFT_MARK = "\u200f";
const FIRST_STRONG_ISOLATE = "\u2068";
const POP_DIRECTIONAL_ISOLATE = "\u2069";

/** Wraps text in a first-strong isolate (U+2068 … U+2069), for right-to-left pages only. */
export function isolateBidi(text: string): string {
  return FIRST_STRONG_ISOLATE + text + POP_DIRECTIONAL_ISOLATE;
}

/**
 * Wraps every `format*` result in first-strong isolates (U+2068 … U+2069), the
 * mechanism UAX #9 gives for text inserted into a paragraph. The formatting
 * region is independent of the UI language, so a right-to-left page shows
 * left-to-right amounts, percentages and times; isolated, "-$1,234.56" keeps
 * its sign in front and "9:30 AM" keeps its order instead of taking the
 * paragraph's direction. Only for right-to-left documents: left-to-right
 * output stays byte for byte as it was. Parsers drop the marks again.
 */
export function isolateFormatting<T extends object>(formatting: T): T {
  const isolated = { ...formatting } as Record<string, unknown>;
  for (const [key, value] of Object.entries(formatting)) {
    if (key.startsWith("format") && typeof value === "function") {
      isolated[key] = (...args: unknown[]) =>
        isolateBidi(String((value as (...a: unknown[]) => unknown)(...args)));
    }
  }
  return isolated as T;
}

export function createAmountFormatting(
  locale: string,
  prepared?: PreparedAmountFormatters,
  currencyRegions?: CurrencyFormattingRegions,
): AmountFormatting {
  const base = createLocaleAmountFormatting(locale, prepared);
  const overrides = Object.entries(currencyRegions ?? {});
  if (overrides.length === 0) return base;

  const byLocale = new Map<string, AmountFormatting>([[base.currencyLocale(""), base]]);
  const byCurrency = new Map<string, AmountFormatting>();
  for (const [currency, region] of overrides) {
    const regionLocale = resolveFormattingLocale(region);
    let formatting = byLocale.get(regionLocale);
    if (!formatting) {
      formatting = createLocaleAmountFormatting(regionLocale);
      byLocale.set(regionLocale, formatting);
    }
    byCurrency.set(currency.toUpperCase(), formatting);
  }
  const forCurrency = (currency: string) => byCurrency.get(currencyFormattingKey(currency)) ?? base;

  return {
    formatAmount: (value, currency, displayCurrency) =>
      forCurrency(currency).formatAmount(value, currency, displayCurrency),
    formatCompactAmount: (value, currency, displayCurrency, currencyDisplay) =>
      forCurrency(currency).formatCompactAmount(value, currency, displayCurrency, currencyDisplay),
    formatPrice: (value, currency, displayCurrency) =>
      forCurrency(currency).formatPrice(value, currency, displayCurrency),
    formatRoundedAmount: (value, currency) =>
      forCurrency(currency).formatRoundedAmount(value, currency),
    formatDecimalAmount: (value, currency, options) =>
      forCurrency(currency).formatDecimalAmount(value, currency, options),
    formatCurrencySymbol: (currency) => forCurrency(currency).formatCurrencySymbol(currency),
    currencyFractionDigits: (currency) => forCurrency(currency).currencyFractionDigits(currency),
    currencyLocale: (currency) => forCurrency(currency).currencyLocale(currency),
  };
}

export function createNumberFormatting(
  locale: string,
  prepared?: PreparedNumberFormatters,
): NumberFormatting {
  const resolvedLocale = resolveFormattingLocale(locale);
  const { decimal, group } = separators(resolvedLocale);
  const decimalFormatter =
    prepared?.decimal ?? new Intl.NumberFormat(resolvedLocale, { useGrouping: true });
  const quantityFormatter =
    prepared?.quantity ??
    new Intl.NumberFormat(resolvedLocale, {
      maximumFractionDigits: 8,
      useGrouping: true,
    });
  const percentFormatters = new Map<string, Intl.NumberFormat>();
  const decimalFormatters = new Map<string, Intl.NumberFormat>();
  const numberParser = new NumberParser(resolvedLocale, { style: "decimal" });
  const numberFormatter = (options: NumberDisplayOptions) => {
    const key = [
      options.style,
      options.notation,
      options.currency,
      options.currencyDisplay,
      options.minimumFractionDigits,
      options.maximumFractionDigits,
      options.minimumSignificantDigits,
      options.maximumSignificantDigits,
      options.signDisplay,
      options.useGrouping,
    ].join(":");
    let formatter = decimalFormatters.get(key);
    if (!formatter) {
      formatter = new Intl.NumberFormat(resolvedLocale, {
        ...options,
        useGrouping: options.useGrouping ?? (options.notation === "compact" ? undefined : true),
      });
      decimalFormatters.set(key, formatter);
    }
    return formatter;
  };

  return {
    decimalSeparator: decimal,
    groupSeparator: group,
    formatPercent(value, options = {}) {
      if (value == null) return "-";
      const format = percentNumberFormat(value, options);
      const key = `${format.notation ?? ""}:${format.maximumFractionDigits}:${format.signDisplay}`;
      let formatter = percentFormatters.get(key);
      if (!formatter) {
        formatter = new Intl.NumberFormat(resolvedLocale, format);
        percentFormatters.set(key, formatter);
      }
      const text = formatter.format(value);
      // Intl opens a signed Arabic figure with a left-to-right mark, which would lay
      // "+482.68 مليون٪" out backwards; its unit makes it right-to-left text.
      return format.notation === "compact" && /\p{Script=Arabic}/u.test(text)
        ? RIGHT_TO_LEFT_MARK + text
        : text;
    },
    formatQuantity(value) {
      const quantity = numeric(value);
      return quantity == null ? "-" : quantityFormatter.format(quantity);
    },
    formatDecimal(value, options) {
      return options
        ? numberFormatter(options).format(value as number)
        : decimalFormatter.format(value as number);
    },
    parseNumber(value) {
      const input = stripFinancialAffixes(
        value.normalize("NFKC").trim().replace(BIDI_CONTROLS, ""),
        resolvedLocale,
      );
      if (!input) return undefined;
      return parsePreparedNumber(input, resolvedLocale, numberParser);
    },
  };
}

export function createDateFormatting(
  locale: string,
  timezone?: string,
  prepared?: PreparedDateFormatters,
): DateFormatting {
  const resolvedLocale = resolveFormattingLocale(locale);
  const defaultDateFormatter =
    prepared?.date ??
    new Intl.DateTimeFormat(resolvedLocale, {
      dateStyle: "medium",
      ...(timezone ? { timeZone: timezone } : {}),
    });
  const defaultCalendarDateFormatter =
    prepared?.calendarDate ??
    new Intl.DateTimeFormat(resolvedLocale, {
      dateStyle: "medium",
      timeZone: "UTC",
    });
  const defaultCalendarDateTimeFormatter =
    prepared?.calendarDateTime ??
    new Intl.DateTimeFormat(resolvedLocale, {
      dateStyle: "medium",
      timeStyle: "short",
      timeZone: "UTC",
    });
  const defaultTimeOfDayFormatter =
    prepared?.timeOfDay ??
    new Intl.DateTimeFormat(resolvedLocale, { timeStyle: "short", timeZone: "UTC" });
  const defaultTimeFormatter =
    prepared?.time ??
    new Intl.DateTimeFormat(resolvedLocale, {
      timeStyle: "short",
      ...(timezone ? { timeZone: timezone } : {}),
    });
  const defaultDateTimeFormatter =
    prepared?.dateTime ??
    new Intl.DateTimeFormat(resolvedLocale, {
      dateStyle: "medium",
      timeStyle: "short",
      ...(timezone ? { timeZone: timezone } : {}),
    });
  const dateFormatters = new Map<string, Intl.DateTimeFormat>();
  const dateFormatter = (options: DateDisplayOptions, applyTimezone: boolean) => {
    const effectiveTimezone = options.timeZone ?? (applyTimezone ? timezone : undefined);
    const key = [
      options.dateStyle,
      options.timeStyle,
      options.year,
      options.month,
      options.day,
      options.weekday,
      options.hour,
      options.minute,
      options.second,
      options.hour12,
      options.hourCycle,
      options.timeZoneName,
      options.timeZone,
      options.calendar,
      effectiveTimezone,
    ].join(":");
    let formatter = dateFormatters.get(key);
    if (!formatter) {
      formatter = new Intl.DateTimeFormat(resolvedLocale, {
        ...options,
        ...(effectiveTimezone ? { timeZone: effectiveTimezone } : {}),
      });
      dateFormatters.set(key, formatter);
    }
    return formatter;
  };

  return {
    formatDate(value, options = {}) {
      const parsed = toDate(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter(options, true).format(parsed)
          : defaultDateFormatter.format(parsed)
        : "-";
    },
    formatCalendarDate(value, options = {}) {
      const parsed = toCalendarDate(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter({ ...options, timeZone: "UTC" }, false).format(parsed.toDate("UTC"))
          : defaultCalendarDateFormatter.format(parsed.toDate("UTC"))
        : "-";
    },
    formatCalendarDateRange(start, end, options = {}) {
      const parsedStart = toCalendarDate(start);
      const parsedEnd = toCalendarDate(end);
      if (!parsedStart || !parsedEnd) return "-";
      const formatter = Object.keys(options).length
        ? dateFormatter({ ...options, timeZone: "UTC" }, false)
        : dateFormatter({ dateStyle: "medium", timeZone: "UTC" }, false);
      return formatter.formatRange(parsedStart.toDate("UTC"), parsedEnd.toDate("UTC"));
    },
    formatCalendarDateTime(value, options = {}) {
      const parsed = toCalendarDateTime(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter({ ...options, timeZone: "UTC" }, false).format(parsed.toDate("UTC"))
          : defaultCalendarDateTimeFormatter.format(parsed.toDate("UTC"))
        : "-";
    },
    formatTimeOfDay(value, options = {}) {
      const parsed = toTime(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter({ ...options, timeZone: "UTC" }, false).format(
              new Date(Date.UTC(1970, 0, 1, parsed.hour, parsed.minute, parsed.second)),
            )
          : defaultTimeOfDayFormatter.format(
              new Date(Date.UTC(1970, 0, 1, parsed.hour, parsed.minute, parsed.second)),
            )
        : "-";
    },
    formatTime(value, options = {}) {
      const parsed = toDate(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter(options, true).format(parsed)
          : defaultTimeFormatter.format(parsed)
        : "-";
    },
    formatDateTime(value, options = {}) {
      const parsed = toDate(value);
      return parsed
        ? Object.keys(options).length
          ? dateFormatter(options, true).format(parsed)
          : defaultDateTimeFormatter.format(parsed)
        : "-";
    },
    parseDate(value) {
      return parseLocalizedDate(value, resolvedLocale);
    },
  };
}

export function createFormatter(
  locale: string,
  timezone?: string,
  prepared?: PreparedFormatters,
): FormattingApi {
  const resolvedLocale = resolveFormattingLocale(locale);
  return {
    locale: resolvedLocale,
    timezone,
    ...createAmountFormatting(resolvedLocale, prepared),
    ...createNumberFormatting(resolvedLocale, prepared),
    ...createDateFormatting(resolvedLocale, timezone, prepared),
  };
}
