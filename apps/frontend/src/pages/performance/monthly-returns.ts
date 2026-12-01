import type { ReturnData } from "@/lib/types";

export interface CalendarReturn {
  value: number;
  /** The history covers only part of this month or year, or it is not over. */
  partial: boolean;
}

export interface YearReturns {
  year: number;
  /** January to December; null for a month with no return. */
  months: (CalendarReturn | null)[];
  /** Null for a year with no return: the series can't measure one after a total loss. */
  total: CalendarReturn | null;
}

const MONTHS = 12;
/** Fewer months than this can't tell an extreme one from the rest. */
const MIN_MONTHS_TO_CAP = 12;
const TYPICAL_LARGE_MONTH = 0.9;
const CAP_OVER_TYPICAL = 2;
const MIN_MONTHS_TO_CAP_YEAR = 6;
const CAP_OVER_NEXT_LARGEST = 3;

function monthStart(year: number, month: number): string {
  return `${year}-${String(month + 1).padStart(2, "0")}-01`;
}

function monthEnd(year: number, month: number): string {
  return new Date(Date.UTC(year, month + 1, 0)).toISOString().slice(0, 10);
}

/**
 * A cumulative time-weighted return series split into calendar months and
 * years, newest year first. Each one runs from the last close before it to its
 * own last close, so months compound to their year and years to the whole
 * return. Only a time-weighted series can be split this way.
 *
 * `start` is the day the return opens on when that is later than the series:
 * the days before it are zeros from before any money came in.
 */
export function monthlyReturns(
  series: ReturnData[],
  { start, today }: { start?: string | null; today: string },
): YearReturns[] {
  const closes = series
    .map(({ date, value }) => ({ date: date.slice(0, 10), value: Number(value) }))
    .filter(({ date, value }) => Number.isFinite(value) && (!start || date >= start))
    .sort((a, b) => a.date.localeCompare(b.date));
  if (closes.length < 2) return [];

  const opening = closes[0];
  const last = closes[closes.length - 1];
  const measure = (from: number, to: number, firstDay: string, lastDay: string) =>
    1 + from > 0
      ? {
          // Not (1 + to) / (1 + from) - 1: its rounding can change the last digit shown.
          value: (to - from) / (1 + from),
          partial: opening.date >= firstDay || last.date < lastDay || today <= lastDay,
        }
      : null;

  const years = new Map<number, (number | null)[]>();
  for (const { date, value } of closes.slice(1)) {
    const year = Number(date.slice(0, 4));
    const months = years.get(year) ?? Array<number | null>(MONTHS).fill(null);
    months[Number(date.slice(5, 7)) - 1] = value;
    years.set(year, months);
  }

  const result: YearReturns[] = [];
  let previous = opening.value;
  for (const [year, lastValues] of years) {
    const yearOpening = previous;
    const months = lastValues.map((value, month) => {
      if (value == null) return null;
      const measured = measure(previous, value, monthStart(year, month), monthEnd(year, month));
      previous = value;
      return measured;
    });
    const total = measure(yearOpening, previous, monthStart(year, 0), monthEnd(year, MONTHS - 1));
    result.push({ year, months, total });
  }
  return result.reverse();
}

/** The sizes of the months that moved, smallest first. */
function movingSizes(months: (CalendarReturn | null)[]): number[] {
  return months
    .flatMap((month) => (month && month.value !== 0 ? [Math.abs(month.value)] : []))
    .sort((a, b) => a - b);
}

/**
 * The monthly return that gets a cell's full shading, the same for every year
 * so that years compare. It is the largest month, unless that one is far beyond
 * the rest: then it stops at twice a typical large month, so the others stay
 * readable.
 */
export function monthlyReturnScale(years: YearReturns[]): number {
  const sizes = movingSizes(years.flatMap(({ months }) => months));
  const largest = sizes[sizes.length - 1] ?? 0;
  if (sizes.length < MIN_MONTHS_TO_CAP) return largest;
  const typical = sizes[Math.floor((sizes.length - 1) * TYPICAL_LARGE_MONTH)];
  return Math.min(largest, typical * CAP_OVER_TYPICAL);
}

/**
 * The monthly return that fills a bar in its own year: only one year's bars are
 * shown, and a crash in another year would flatten them. A crash is shown in
 * full. Only a month over three times the next largest is cut short.
 */
export function yearBarScale({ months }: YearReturns): number {
  const sizes = movingSizes(months);
  const largest = sizes[sizes.length - 1] ?? 0;
  if (sizes.length < MIN_MONTHS_TO_CAP_YEAR) return largest;
  return Math.min(largest, sizes[sizes.length - 2] * CAP_OVER_NEXT_LARGEST);
}
