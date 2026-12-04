import { CalendarDate, getLocalTimeZone } from "@internationalized/date";
import * as React from "react";
import { useTranslation } from "react-i18next";

import { cn } from "../../lib/utils";
import { useLocalizationSettings } from "../formatting-provider";

type Part = "day" | "month" | "year";

interface DatePattern {
  order: [Part, Part, Part];
  separators: [string, string];
}

const DIGITS: Record<Part, number> = { day: 2, month: 2, year: 4 };
const PLACEHOLDERS: Record<Part, string> = { day: "dd", month: "mm", year: "yyyy" };

/** Order of day, month and year in the locale's numeric dates, and what separates them. */
function datePattern(locale: string): DatePattern {
  const fallback: DatePattern = { order: ["day", "month", "year"], separators: ["/", "/"] };
  let parts: Intl.DateTimeFormatPart[];
  try {
    parts = new Intl.DateTimeFormat(locale, { day: "2-digit", month: "2-digit", year: "numeric" }).formatToParts(
      new Date(2026, 11, 31),
    );
  } catch {
    return fallback;
  }
  const order: Part[] = [];
  const separators: string[] = [];
  let literal = "";
  for (const part of parts) {
    if (part.type === "day" || part.type === "month" || part.type === "year") {
      if (order.length > 0) separators.push(literal || "/");
      order.push(part.type);
      literal = "";
    } else if (part.type === "literal") {
      // Direction marks would be typed over invisibly.
      literal += part.value.replace(/[‎‏؜]/g, "");
    }
  }
  if (order.length !== 3 || new Set(order).size !== 3) return fallback;
  return { order: order as DatePattern["order"], separators: [separators[0], separators[1]] };
}

interface Typed {
  groups: [string, string, string];
  /** The group being typed; earlier ones are complete. */
  index: number;
}

/**
 * The digits typed so far, in the pattern's groups. A digit past a full group
 * starts the next one, and a separator typed after a single-digit day or month
 * pads it with a zero.
 */
function readTyped(raw: string, pattern: DatePattern): Typed {
  const groups: Typed["groups"] = ["", "", ""];
  let index = 0;
  for (const char of raw) {
    if (char >= "0" && char <= "9") {
      if (groups[index].length === DIGITS[pattern.order[index]]) {
        if (index === 2) break;
        index += 1;
      }
      groups[index] += char;
    } else if (groups[index].length > 0 && index < 2) {
      const part = pattern.order[index];
      if (groups[index].length < DIGITS[part]) {
        if (part === "year") continue;
        groups[index] = groups[index].padStart(DIGITS[part], "0");
      }
      index += 1;
    }
  }
  return { groups, index };
}

function formatTyped({ groups, index }: Typed, pattern: DatePattern) {
  let text = groups[0];
  for (let k = 1; k <= index; k++) text += pattern.separators[k - 1] + groups[k];
  return text;
}

function formatDate(date: Date, pattern: DatePattern) {
  const values: Record<Part, number> = { day: date.getDate(), month: date.getMonth() + 1, year: date.getFullYear() };
  const groups = pattern.order.map((part) => String(values[part]).padStart(DIGITS[part], "0")) as Typed["groups"];
  return formatTyped({ groups, index: 2 }, pattern);
}

/** The typed date once every digit is in: a date, or "invalid" for one like 31/02. */
function typedDate({ groups }: Typed, pattern: DatePattern): CalendarDate | "invalid" | null {
  if (groups.some((group, k) => group.length < DIGITS[pattern.order[k]])) return null;
  const values = Object.fromEntries(pattern.order.map((part, k) => [part, Number(groups[k])])) as Record<Part, number>;
  if (values.year < 1000 || values.month < 1 || values.month > 12 || values.day < 1) return "invalid";
  const month = new CalendarDate(values.year, values.month, 1);
  if (values.day > month.calendar.getDaysInMonth(month)) return "invalid";
  return month.set({ day: values.day });
}

/** The month the typed digits already name, so the calendar can follow them. */
function typedMonth({ groups }: Typed, pattern: DatePattern): CalendarDate | null {
  const at = (part: Part) => groups[pattern.order.indexOf(part)];
  const year = at("year");
  const month = Number(at("month"));
  if (year.length < 4 || at("month").length < 2 || month < 1 || month > 12 || Number(year) < 1000) return null;
  return new CalendarDate(Number(year), month, 1);
}

function digitsIn(text: string) {
  return text.replace(/\D/g, "").length;
}

/** Position just after the `count`th digit of `text`. */
function afterDigits(text: string, count: number) {
  if (count === 0) return 0;
  let seen = 0;
  for (let i = 0; i < text.length; i++) {
    if (text[i] >= "0" && text[i] <= "9" && ++seen === count) return i + 1;
  }
  return text.length;
}

function toDate(date: CalendarDate) {
  return date.toDate(getLocalTimeZone());
}

function sameDay(a: Date | undefined, b: Date | undefined) {
  if (!a || !b) return a === b;
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

interface DateTextFieldProps {
  value: Date | undefined;
  /** Called with a complete date, or `undefined` once the field is emptied. */
  onChange: (date: Date | undefined) => void;
  /** Called once the typed digits name a month, so a calendar can follow them. */
  onTypedMonth?: (month: CalendarDate) => void;
  /** Called when the text starts or stops reading as a date: empty, or a whole valid date. */
  onReadableChange?: (readable: boolean) => void;
  onFocus?: () => void;
  onKeyDown?: (event: React.KeyboardEvent<HTMLInputElement>) => void;
  /** A new value rewrites the text from `value`, even when the date is the same. */
  resetKey?: number;
  id?: string;
  "aria-label"?: string;
  disabled?: boolean;
  isInvalid?: boolean;
  className?: string;
}

/**
 * A date typed as plain text in the locale's order: separators appear as the
 * digits come, so 15032026 reads 15/03/2026, and the whole text can be
 * selected and replaced like any other field.
 */
export function DateTextField({
  value,
  onChange,
  onTypedMonth,
  onReadableChange,
  onFocus,
  onKeyDown,
  resetKey,
  id,
  "aria-label": ariaLabel,
  disabled,
  isInvalid,
  className,
}: DateTextFieldProps) {
  const { t } = useTranslation();
  // The formatting region sets the order, as it does for every date shown;
  // the interface language may read dates the other way.
  const { locale } = useLocalizationSettings();
  const pattern = React.useMemo(() => datePattern(locale), [locale]);

  const [text, setText] = React.useState(() => (value ? formatDate(value, pattern) : ""));
  const [shown, setShown] = React.useState(value);
  // The text is read in the current pattern, so a new locale order rewrites it;
  // an edit that is not a date yet stays as typed, still flagged to the caller.
  const [shownPattern, setShownPattern] = React.useState(pattern);
  const [shownReset, setShownReset] = React.useState(resetKey);
  if (!sameDay(shown, value) || shownPattern !== pattern || shownReset !== resetKey) {
    const onlyPattern = sameDay(shown, value) && shownReset === resetKey;
    const editing = text !== "" && !(typedDate(readTyped(text, shownPattern), shownPattern) instanceof CalendarDate);
    setShown(value);
    setShownPattern(pattern);
    setShownReset(resetKey);
    if (!(onlyPattern && editing)) setText(value ? formatDate(value, pattern) : "");
  }

  const inputRef = React.useRef<HTMLInputElement>(null);
  const caretRef = React.useRef<number | null>(null);
  React.useLayoutEffect(() => {
    if (caretRef.current == null || !inputRef.current) return;
    inputRef.current.setSelectionRange(caretRef.current, caretRef.current);
    caretRef.current = null;
  }, [text]);

  const complete = typedDate(readTyped(text, pattern), pattern);

  const handleChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const input = event.target.value;
    // A pasted ISO date (2026-03-15) is read in the field's own order.
    const iso = /^\s*(\d{4})-(\d{2})-(\d{2})\s*$/.exec(input);
    const raw = iso
      ? formatTyped(
          {
            groups: pattern.order.map(
              (part) => ({ year: iso[1], month: iso[2], day: iso[3] })[part],
            ) as Typed["groups"],
            index: 2,
          },
          pattern,
        )
      : input;
    const caret = iso ? raw.length : (event.target.selectionStart ?? raw.length);
    const next = readTyped(raw, pattern);
    const nextText = formatTyped(next, pattern);
    caretRef.current = caret >= raw.length ? nextText.length : afterDigits(nextText, digitsIn(raw.slice(0, caret)));
    setText(nextText);

    const date = typedDate(next, pattern);
    const readable = nextText === "" || date instanceof CalendarDate;
    if (readable !== (text === "" || complete instanceof CalendarDate)) onReadableChange?.(readable);
    const month = date instanceof CalendarDate ? date : typedMonth(next, pattern);
    if (month) onTypedMonth?.(month);
    if (date instanceof CalendarDate) {
      const nextValue = toDate(date);
      if (!sameDay(nextValue, value)) {
        setShown(nextValue);
        onChange(nextValue);
      }
    } else if (nextText === "" && value) {
      setShown(undefined);
      onChange(undefined);
    }
  };

  const placeholder = formatTyped(
    {
      groups: pattern.order.map((part) => t(`ui:datePicker.${part}Placeholder`, PLACEHOLDERS[part])) as Typed["groups"],
      index: 2,
    },
    pattern,
  );

  return (
    <input
      ref={inputRef}
      id={id}
      type="text"
      inputMode="numeric"
      autoComplete="off"
      spellCheck={false}
      // Digits and separators keep their typing order in a right-to-left page.
      dir="ltr"
      aria-label={ariaLabel}
      aria-invalid={isInvalid || complete === "invalid" || undefined}
      placeholder={placeholder}
      value={text}
      disabled={disabled}
      onChange={handleChange}
      onFocus={onFocus}
      onKeyDown={onKeyDown}
      className={cn(
        // 16px text keeps phones from zooming in on focus.
        "dark:bg-input/30 border-input bg-input-bg placeholder:text-muted-foreground/70 h-9 w-full min-w-0 rounded-md border px-3 text-start text-base tabular-nums outline-none sm:text-sm",
        "focus-visible:outline-ring focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid",
        "aria-invalid:border-destructive aria-invalid:text-destructive disabled:cursor-not-allowed disabled:opacity-50",
        className,
      )}
    />
  );
}
