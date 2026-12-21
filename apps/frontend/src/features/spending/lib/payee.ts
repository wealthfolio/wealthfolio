import type { TFunction } from "i18next";

import type { Payee, PayeeSummary, PayeeValue } from "../types/payee";
import type { CategorizationRule } from "../types/rule";
import { OFFER_TOAST_CLASS } from "./toast";

/** In a payee filter, the transactions without a payee. */
export const NO_PAYEE_FILTER = "__none__";

/**
 * A name as search reads it: lowercase, without apostrophes, with punctuation
 * and spaces as one space, trimmed, so "joes" finds "Joe's". `+` and `&` stay.
 * It never decides that two names are one payee: see {@link sameName}.
 */
export function searchKey(name: string): string {
  return words(name, (char) => isAsciiSeparator(char) || /[\p{P}\s]/u.test(char));
}

/**
 * Whether two names are one as the backend compares them, as far as the
 * frontend can tell: without case, apostrophes, ASCII punctuation or spaces.
 * The backend may read more names as one; it never reads these apart.
 */
export function sameName(a: string, b: string): boolean {
  return nameKey(a) === nameKey(b);
}

/** A name as {@link sameName} compares it; empty when it names nothing. */
export function nameKey(name: string): string {
  return words(name, (char) => isAsciiSeparator(char) || /\p{White_Space}/u.test(char));
}

/** ASCII but a letter, a digit, `+` or `&`, of a lowercase name. */
function isAsciiSeparator(char: string): boolean {
  return char < "\u0080" && !/[a-z0-9+&]/.test(char);
}

/** The name lowercase, without apostrophes, with separators as one space. */
function words(name: string, isSeparator: (char: string) => boolean): string {
  return Array.from(name.toLowerCase().replace(/['’‘`´ʼ]/g, ""), (char) =>
    char !== "&" && isSeparator(char) ? " " : char,
  )
    .join("")
    .split(" ")
    .filter(Boolean)
    .join(" ");
}

/**
 * The payee each stored reference stands for. A merged payee's ID gives the
 * payee it was merged into; a payee this device does not have is absent.
 */
/** The rules that set or match a payee, also by a payee merged into it. */
export function rulesOfPayee(rules: readonly CategorizationRule[], payee: Payee) {
  const ids = new Set([payee.id, ...payee.mergedIds]);
  return rules.filter(
    (rule) =>
      (rule.payeeId && ids.has(rule.payeeId)) || (rule.matchPayeeId && ids.has(rule.matchPayeeId)),
  );
}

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

/** Another payee that has this name, by {@link sameName}. */
export function payeeNamed(payees: readonly Payee[], name: string, exceptId?: string) {
  const needle = nameKey(name);
  return payees.find((payee) => payee.id !== exceptId && nameKey(payee.name) === needle);
}

/** How long a toast that can undo a payee change stays. */
const UNDO_DURATION = 12_000;

/** The options of a toast that offers to undo a payee change. */
export function payeeUndoToast(t: TFunction, undo: () => void) {
  return {
    duration: UNDO_DURATION,
    className: OFFER_TOAST_CLASS,
    action: { label: t("spending:payeeSuggestions.undo"), onClick: undo },
  };
}
