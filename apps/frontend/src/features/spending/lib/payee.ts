import type { Payee, PayeeSummary, PayeeUsage, PayeeValue } from "../types/payee";

/** In a payee filter, the transactions without a payee. */
export const NO_PAYEE_FILTER = "__none__";

/**
 * The form payee names are compared in, as the backend's
 * `normalize_payee_name` gives it: lowercase, without apostrophes, with other
 * punctuation read as a space, trimmed and single-spaced. `+`, `&` and
 * combining marks are kept.
 */
export function normalizePayeeName(name: string): string {
  return name
    .toLowerCase()
    .replace(/['’‘`´ʼ]/g, "")
    .replace(/[^\p{Alphabetic}\p{N}+&]/gu, (char) => (isCombiningMark(char) ? char : " "))
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * Combining marks, such as the accent of an `á` written as `a` and U+0301, or
 * the voicing mark of a `ぎ` written as `き` and U+3099: part of their letter,
 * never a space. The backend's `COMBINING_MARKS` lists the same.
 */
const COMBINING_MARKS: readonly (readonly [number, number])[] = [
  [0x0300, 0x036f],
  [0x1ab0, 0x1aff],
  [0x1dc0, 0x1dff],
  [0x20d0, 0x20ff],
  [0x3099, 0x309a],
  [0xfe20, 0xfe2f],
];

function isCombiningMark(char: string): boolean {
  const code = char.codePointAt(0) ?? 0;
  return COMBINING_MARKS.some(([first, last]) => code >= first && code <= last);
}

/**
 * The payee each stored reference stands for. A merged payee's ID gives the
 * payee it was merged into; a payee this device does not have is absent.
 */
export function indexPayees(payees: readonly Payee[]): Map<string, Payee> {
  const index = new Map<string, Payee>();
  for (const payee of payees) {
    for (const id of [payee.id, ...payee.mergedIds]) index.set(id, payee);
  }
  return index;
}

/** The ID to save for a form's payee, creating the payee of a new name. */
export async function resolvePayeeId(
  value: PayeeValue | null | undefined,
  create: (name: string) => Promise<PayeeSummary>,
): Promise<string | null> {
  if (!value) return null;
  return "id" in value ? value.id : (await create(value.name)).id;
}

/** Another payee that has this name. */
export function payeeNamed(payees: readonly Payee[], name: string, exceptId?: string) {
  const needle = normalizePayeeName(name);
  return payees.find((payee) => payee.id !== exceptId && normalizePayeeName(payee.name) === needle);
}

/**
 * Pairs that look like one payee: they have the same brand, or the same name,
 * as two devices can each create one. The payee with more transactions stays.
 */
export function suggestPayeeMerges(
  payees: readonly Payee[],
  usage?: ReadonlyMap<string, PayeeUsage>,
): { source: Payee; target: Payee }[] {
  const count = (payee: Payee) => usage?.get(payee.id)?.transactionCount ?? 0;
  const kept: Payee[] = [];
  const pairs: { source: Payee; target: Payee }[] = [];
  for (const payee of [...payees].sort((a, b) => count(b) - count(a))) {
    const target = kept.find(
      (other) =>
        (payee.brandKey && payee.brandKey === other.brandKey) ||
        normalizePayeeName(payee.name) === normalizePayeeName(other.name),
    );
    if (target) pairs.push({ source: payee, target });
    else kept.push(payee);
  }
  return pairs;
}
