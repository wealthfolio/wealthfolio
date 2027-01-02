import { NumberParser } from "@internationalized/number";

// The number a date segment shows. On iOS, react-aria's segments are text boxes with no
// numeric value, so the number comes from the text, without its direction marks.
export function dateSegmentNumber(segment: HTMLElement, locale: string): number {
  const value = segment.getAttribute("aria-valuenow");
  if (value !== null) return Number(value);
  return new NumberParser(locale).parse((segment.textContent ?? "").replace(/[⁦-⁩]/g, ""));
}
