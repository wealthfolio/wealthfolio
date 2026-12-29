import { getCachedNumberFormat } from "../../lib/formatting";

/** Arabic letters, or the marks Intl puts in right-to-left figures without any. */
const RTL_TEXT = /[\u200f\u061c\p{Script=Arabic}]/u;

interface IntlNumberTextProps {
  value: number;
  locale: string;
  format: Intl.NumberFormatOptions;
  /** Follows the figure, such as the "p" of a price in pence. */
  suffix?: string;
  "aria-hidden"?: boolean;
}

/**
 * A figure as text, in its own direction whatever the page's. A right-to-left one
 * read left to right has its sign away from the front of its digits; its currency is
 * isolated, so "US$" doesn't read "$US" there.
 */
export function IntlNumberText({ value, locale, format, suffix, ...props }: IntlNumberTextProps) {
  const parts = getCachedNumberFormat(locale, format).formatToParts(value);
  const text = parts.map((part) => part.value).join("");
  const isRtl = RTL_TEXT.test(text);
  return (
    <span dir={isRtl ? "rtl" : "ltr"} {...props}>
      {isRtl
        ? parts.map((part, index) => (part.type === "currency" ? <bdi key={index}>{part.value}</bdi> : part.value))
        : text}
      {suffix}
    </span>
  );
}
