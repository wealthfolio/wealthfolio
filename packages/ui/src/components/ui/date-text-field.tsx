import { CalendarDate, getLocalTimeZone, today } from "@internationalized/date";
import { useLocale } from "@react-aria/i18n";
import * as React from "react";
import { Popover } from "react-aria-components";
import { useTranslation } from "react-i18next";

import { cn } from "../../lib/utils";
import { Icons } from "./icons";
import { usePortalScopeProps } from "./portal-scope";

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

function toCalendarDate(date: Date) {
  return new CalendarDate(date.getFullYear(), date.getMonth() + 1, date.getDate());
}

function sameDay(a: Date | undefined, b: Date | undefined) {
  if (!a || !b) return a === b;
  return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
}

export interface DateTextFieldCalendar {
  close: () => void;
  /** Whether the calendar shows beside the field, which keeps the focus for typing. */
  keepFieldFocus: boolean;
  focusedValue: CalendarDate;
  onFocusChange: (date: CalendarDate) => void;
}

interface DateTextFieldProps {
  value: Date | undefined;
  /** Called with a complete date, or `undefined` once the field is emptied. */
  onChange: (date: Date | undefined) => void;
  "aria-label": string;
  disabled?: boolean;
  isInvalid?: boolean;
  /** The month the calendar opens on while the field is empty; the current one otherwise. */
  emptyMonth?: Date;
  renderCalendar: (calendar: DateTextFieldCalendar) => React.ReactNode;
  onCalendarClose?: () => void;
  /** "filter" matches a toolbar's compact filter buttons; "field" a form field, full width. */
  appearance?: "filter" | "field";
  className?: string;
}

/**
 * A date typed as plain text in the locale's order: separators appear as the
 * digits come, so 15032026 reads 15/03/2026. A click shows the calendar
 * beside it; its button or Arrow Down moves the focus into the calendar. A
 * tap only brings up the keyboard, which the calendar would sit under.
 */
export function DateTextField({
  value,
  onChange,
  "aria-label": ariaLabel,
  disabled,
  isInvalid,
  emptyMonth,
  renderCalendar,
  onCalendarClose,
  appearance = "filter",
  className,
}: DateTextFieldProps) {
  const { t } = useTranslation();
  const { locale } = useLocale();
  const scopeProps = usePortalScopeProps();
  const pattern = React.useMemo(() => datePattern(locale), [locale]);

  const [text, setText] = React.useState(() => (value ? formatDate(value, pattern) : ""));
  const [shown, setShown] = React.useState(value);
  // The text is read in the current pattern, so a new locale order rewrites it.
  const [shownPattern, setShownPattern] = React.useState(pattern);
  if (!sameDay(shown, value) || shownPattern !== pattern) {
    setShown(value);
    setShownPattern(pattern);
    setText(value ? formatDate(value, pattern) : "");
  }

  const inputRef = React.useRef<HTMLInputElement>(null);
  const groupRef = React.useRef<HTMLDivElement>(null);
  const popoverRef = React.useRef<HTMLElement>(null);
  const caretRef = React.useRef<number | null>(null);
  React.useLayoutEffect(() => {
    if (caretRef.current == null || !inputRef.current) return;
    inputRef.current.setSelectionRange(caretRef.current, caretRef.current);
    caretRef.current = null;
  }, [text]);

  const [open, setOpen] = React.useState(false);
  // Kept while the calendar animates out, so it does not switch modes as it closes.
  const [mode, setMode] = React.useState<"field" | "calendar">("field");
  const [focused, setFocused] = React.useState<CalendarDate>(() => today(getLocalTimeZone()));
  const pointerTypeRef = React.useRef("mouse");

  const typed = readTyped(text, pattern);
  const complete = typedDate(typed, pattern);

  const show = (nextMode: "field" | "calendar") => {
    if (disabled) return;
    if (!open) {
      const typedValue = complete instanceof CalendarDate ? complete : typedMonth(typed, pattern);
      const shownValue = value ?? emptyMonth;
      setFocused(typedValue ?? (shownValue ? toCalendarDate(shownValue) : today(getLocalTimeZone())));
    }
    setMode(nextMode);
    setOpen(true);
  };

  const close = () => {
    if (!open) return;
    setOpen(false);
    onCalendarClose?.();
    if (mode === "calendar") inputRef.current?.focus();
  };

  const isInside = (node: EventTarget | null) =>
    node instanceof Node && (!!groupRef.current?.contains(node) || !!popoverRef.current?.contains(node));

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
    const month = date instanceof CalendarDate ? date : typedMonth(next, pattern);
    if (month) setFocused(month);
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

  // Wide enough for a whole date as well as the placeholder, which can be one
  // character a part (年/月/日).
  const fieldWidth = Math.max(
    placeholder.length,
    pattern.order.reduce((width, part) => width + DIGITS[part], 0) +
      pattern.separators[0].length +
      pattern.separators[1].length,
  );

  return (
    <>
      <div
        ref={groupRef}
        className={cn(
          "flex items-center gap-1 rounded-md",
          appearance === "filter" && "bg-muted/90 shadow-inner-xs dark:bg-muted/90 h-8 px-2.5 text-sm",
          // 16px text keeps phones from zooming in on focus.
          appearance === "field" &&
            "dark:bg-input/30 border-input bg-input-bg h-input-height w-full border ps-3 text-base sm:text-sm",
          "has-[input:focus-visible]:outline-solid has-[input:focus-visible]:outline-ring has-[input:focus-visible]:outline-2 has-[input:focus-visible]:outline-offset-2",
          disabled && "cursor-not-allowed opacity-50",
          className,
        )}
      >
        <input
          ref={inputRef}
          type="text"
          inputMode="numeric"
          autoComplete="off"
          spellCheck={false}
          // Digits and separators keep their typing order in a right-to-left page.
          dir="ltr"
          aria-label={ariaLabel}
          aria-invalid={isInvalid || complete === "invalid" || undefined}
          aria-haspopup="dialog"
          aria-expanded={open}
          placeholder={placeholder}
          value={text}
          disabled={disabled}
          onChange={handleChange}
          onPointerDown={(event) => {
            pointerTypeRef.current = event.pointerType;
          }}
          onClick={() => {
            if (pointerTypeRef.current !== "touch") show("field");
          }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown" && !event.altKey) {
              event.preventDefault();
              show("calendar");
            } else if (event.key === "Escape" && open) {
              event.preventDefault();
              close();
            }
          }}
          onBlur={(event) => {
            if (!isInside(event.relatedTarget)) close();
          }}
          style={appearance === "filter" ? { width: `${fieldWidth + 1}ch` } : undefined}
          className={cn(
            "placeholder:text-muted-foreground/70 min-w-0 bg-transparent text-start tabular-nums outline-none",
            appearance === "field" && "flex-1",
            "aria-invalid:text-destructive",
          )}
        />
        <button
          type="button"
          disabled={disabled}
          aria-label={t("ui:datePicker.pick", "Pick a date")}
          aria-haspopup="dialog"
          aria-expanded={open}
          onClick={() => (open && mode === "calendar" ? close() : show("calendar"))}
          className={cn(
            "text-muted-foreground/80 hover:text-foreground focus-visible:outline-ring flex size-6 items-center justify-center rounded-sm transition-[color] outline-none focus-visible:outline-2 focus-visible:outline-solid",
            // A full touch target at the field's end; in the compact filter, an
            // invisible one around the icon.
            appearance === "field" && "size-11 rounded-full",
            appearance === "filter" && "pointer-coarse:after:absolute pointer-coarse:after:-inset-2.5 relative",
          )}
        >
          <Icons.CalendarIcon size={16} />
        </button>
      </div>
      <Popover
        {...scopeProps}
        ref={popoverRef}
        triggerRef={groupRef}
        isOpen={open}
        onOpenChange={(isOpen) => {
          if (!isOpen) close();
        }}
        isNonModal
        placement="bottom start"
        offset={4}
        className="bg-background text-popover-foreground data-entering:animate-in data-exiting:animate-out data-entering:fade-in-0 data-exiting:fade-out-0 data-entering:zoom-in-95 data-exiting:zoom-out-95 data-[placement=bottom]:slide-in-from-top-2 data-[placement=top]:slide-in-from-bottom-2 z-50 rounded-lg border shadow-lg outline-hidden"
      >
        {/* `data-open` marks it as an open popup, so Back closes it first. */}
        <div
          data-open=""
          className="max-h-[inherit] overflow-auto p-2 outline-none"
          style={{ pointerEvents: "auto" }}
          // Beside the field, pressing inside leaves the focus in it for typing.
          onMouseDown={(event) => {
            if (mode === "field") event.preventDefault();
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              close();
            }
          }}
          onBlur={(event) => {
            if (mode === "calendar" && !isInside(event.relatedTarget)) close();
          }}
        >
          {renderCalendar({
            close,
            keepFieldFocus: mode === "field",
            focusedValue: focused,
            onFocusChange: setFocused,
          })}
        </div>
      </Popover>
    </>
  );
}
