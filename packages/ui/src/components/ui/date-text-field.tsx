import { CalendarDate, getLocalTimeZone } from "@internationalized/date";
import * as React from "react";
import { useTranslation } from "react-i18next";

import { normalizeLocalizedDigits, stripBidiControls } from "../../lib/formatting";
import { cn } from "../../lib/utils";
import { useLocalizationSettings } from "../formatting-provider";

type Part = "day" | "month" | "year";

interface DatePattern {
  order: [Part, Part, Part];
  separators: [string, string];
  suffix?: string;
}

const DIGITS: Record<Part, number> = { day: 2, month: 2, year: 4 };
const PLACEHOLDER_PARTS: Record<Part, string> = { day: "dd", month: "mm", year: "yyyy" };

/** Order of day, month and year in the locale's numeric dates, and what separates them. */
function datePattern(locale: string): DatePattern {
  const fallback: DatePattern = { order: ["day", "month", "year"], separators: ["/", "/"] };
  let parts: Intl.DateTimeFormatPart[];
  try {
    parts = new Intl.DateTimeFormat(locale, {
      calendar: "gregory",
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
    }).formatToParts(new Date(2026, 11, 31));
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
      literal += stripBidiControls(part.value);
    }
  }
  if (order.length !== 3 || new Set(order).size !== 3) return fallback;
  return {
    order: order as DatePattern["order"],
    separators: [separators[0], separators[1]],
    suffix: literal.trim(),
  };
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
function readTyped(raw: string, pattern: DatePattern): Typed | null {
  const groups: Typed["groups"] = ["", "", ""];
  let index = 0;
  const text = raw.replace(/\s/gu, "");
  for (let position = 0; position < text.length; position++) {
    const char = text[position];
    if (char >= "0" && char <= "9") {
      if (groups[index].length === DIGITS[pattern.order[index]]) {
        if (index === 2) return null;
        index += 1;
      }
      groups[index] += char;
    } else {
      // A final separator in a regional date, such as ko-KR, completes its last part.
      if (index === 2 && groups[index] && pattern.suffix === text.slice(position)) {
        const part = pattern.order[index];
        if (part !== "year") groups[index] = groups[index].padStart(DIGITS[part], "0");
        break;
      }
      const isSeparator = "/.-".includes(char) || pattern.separators.some((separator) => separator.includes(char));
      if (!isSeparator || !groups[index] || index === 2) return null;
      const part = pattern.order[index];
      if (groups[index].length < DIGITS[part]) {
        if (part === "year") return null;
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
  /** A complete date, a deliberately empty field, or text that cannot be applied yet. */
  onChange: (date: Date | undefined | "unreadable") => void;
  /** Changes when a calendar selection replaces the field, even if the date is the same. */
  resetKey: number;
  /** Called once the typed digits name a month, so a calendar can follow them. */
  onTypedMonth?: (month: CalendarDate) => void;
  onFocus?: () => void;
  onKeyDown?: (event: React.KeyboardEvent<HTMLInputElement>) => void;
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
  resetKey,
  onTypedMonth,
  onFocus,
  onKeyDown,
  id,
  "aria-label": ariaLabel,
  disabled,
  isInvalid,
  className,
}: DateTextFieldProps) {
  const { t, i18n } = useTranslation();
  // The formatting region sets the order, as it does for every date shown;
  // the interface language may read dates the other way.
  const { locale } = useLocalizationSettings();
  const pattern = React.useMemo(() => datePattern(locale), [locale]);
  const digitFormatter = React.useMemo(() => new Intl.NumberFormat(locale), [locale]);
  const localize = (text: string) => text.replace(/\d/g, (digit) => digitFormatter.format(Number(digit)));
  const errorId = React.useId();

  const [text, setText] = React.useState(() => (value ? localize(formatDate(value, pattern)) : ""));
  const [shown, setShown] = React.useState(value);
  const [shownPattern, setShownPattern] = React.useState(pattern);
  const [shownReset, setShownReset] = React.useState(resetKey);
  const [status, setStatus] = React.useState<"readable" | "partial" | "invalid">("readable");
  const [showError, setShowError] = React.useState(false);
  if (!sameDay(shown, value) || shownReset !== resetKey) {
    setShown(value);
    setShownReset(resetKey);
    setShownPattern(pattern);
    setText(value ? localize(formatDate(value, pattern)) : "");
    setStatus("readable");
    setShowError(false);
  } else if (shownPattern !== pattern) {
    setShownPattern(pattern);
    if (status === "readable") setText(value ? localize(formatDate(value, pattern)) : "");
  }

  const inputRef = React.useRef<HTMLInputElement>(null);
  const caretRef = React.useRef<number | null>(null);
  const composing = React.useRef(false);
  React.useLayoutEffect(() => {
    if (caretRef.current == null || !inputRef.current) return;
    inputRef.current.setSelectionRange(caretRef.current, caretRef.current);
    caretRef.current = null;
  });

  const readInput = (input: string, caret: number | null) => {
    const normalize = (value: string) => normalizeLocalizedDigits(stripBidiControls(value.normalize("NFKC")), locale);
    const normalized = normalize(input);
    // Accept pasted ISO dates regardless of the order in the selected region.
    const iso = /^(\d{4})-(\d{2})-(\d{2})$/.exec(normalized.trim());
    const next: Typed | null = iso
      ? {
          groups: pattern.order.map((part) => ({ year: iso[1], month: iso[2], day: iso[3] })[part]) as Typed["groups"],
          index: 2,
        }
      : readTyped(normalized, pattern);
    const date = next ? typedDate(next, pattern) : "invalid";
    // Keep invalid input visible, including unsupported characters or extra digits.
    const nextText =
      next && date !== "invalid" && (!input || /\d/u.test(normalized)) ? localize(formatTyped(next, pattern)) : input;
    if (nextText !== input) {
      const position = caret ?? input.length;
      const asciiText = normalize(nextText);
      caretRef.current =
        iso || position >= input.length
          ? nextText.length
          : afterDigits(asciiText, digitsIn(normalize(input.slice(0, position))));
    }
    setText(nextText);

    const month = date instanceof CalendarDate ? date : next && typedMonth(next, pattern);
    if (month) onTypedMonth?.(month);
    if (date instanceof CalendarDate || nextText === "") {
      const nextValue = date instanceof CalendarDate ? toDate(date) : undefined;
      setShown(nextValue);
      setStatus("readable");
      setShowError(false);
      onChange(nextValue);
    } else {
      setStatus(date === "invalid" ? "invalid" : "partial");
      onChange("unreadable");
    }
  };

  const hasError = status === "invalid" || (showError && status === "partial");
  const [first, second, third] = pattern.order;
  const [firstSeparator, secondSeparator] = pattern.separators;
  const isRtl = i18n.dir() === "rtl";
  const placeholderPart = (part: Part) => {
    const label = t(`ui:datePicker.${part}Placeholder`, PLACEHOLDER_PARTS[part]);
    // Isolate each RTL label so the LTR input keeps the regional date order.
    return isRtl ? `\u2067${label}\u2069` : label;
  };
  const placeholder =
    placeholderPart(first) + firstSeparator + placeholderPart(second) + secondSeparator + placeholderPart(third);

  return (
    <>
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
        aria-describedby={hasError ? errorId : undefined}
        aria-invalid={isInvalid || hasError || undefined}
        placeholder={placeholder}
        value={text}
        disabled={disabled}
        onChange={(event) => {
          const { value: input, selectionStart } = event.currentTarget;
          if (composing.current) {
            setText(input);
            setStatus("partial");
            onChange("unreadable");
          } else {
            readInput(input, selectionStart);
          }
        }}
        onCompositionStart={() => {
          composing.current = true;
        }}
        onCompositionEnd={(event) => {
          composing.current = false;
          readInput(event.currentTarget.value, event.currentTarget.selectionStart);
        }}
        onFocus={onFocus}
        onBlur={() => setShowError(true)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.nativeEvent.isComposing) setShowError(true);
          onKeyDown?.(event);
        }}
        className={cn(
          // 16px text keeps phones from zooming in on focus.
          "dark:bg-input/30 border-input bg-input-bg placeholder:text-muted-foreground h-9 w-full min-w-0 rounded-md border px-3 text-start text-base tabular-nums outline-none sm:text-sm",
          "focus-visible:outline-ring focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid",
          "aria-invalid:border-destructive aria-invalid:text-destructive disabled:cursor-not-allowed disabled:opacity-50",
          className,
        )}
      />
      {hasError && (
        <p id={errorId} className="text-destructive text-xs">
          {t("ui:datePicker.invalidDate")}
        </p>
      )}
    </>
  );
}
