import type { Payee, PayeeSummary, PayeeUsage, PayeeValue } from "../types/payee";

/** In a payee filter, the transactions without a payee. */
export const NO_PAYEE_FILTER = "__none__";

/**
 * The form payee names are compared in, as the backend's
 * `normalize_payee_name` gives it: lowercase, without apostrophes, with
 * punctuation and spaces read as one space, trimmed. `+` and `&` are kept, and
 * so are letters, digits and marks of every script, also a mark written apart
 * from its letter.
 */
export function normalizePayeeName(name: string): string {
  return Array.from(name.toLowerCase().replace(/['’‘`´ʼ]/g, ""), (char) =>
    isSeparator(char) ? " " : char,
  )
    .join("")
    .split(" ")
    .filter(Boolean)
    .join(" ");
}

/**
 * Punctuation and spaces outside ASCII, by code point, as both sides read them
 * without Unicode tables. The backend's `SEPARATORS` lists the same.
 */
// Letters and numbers inside these blocks stay: ª µ º, ² ³ ¹ ¼ ½ ¾, the
// zero-width joiners Persian and Indic words need, and 々 〆 〇 〻 〼.
const SEPARATORS: readonly (readonly [number, number])[] = [
  [0x0085, 0x0085],
  [0x00a0, 0x00a9],
  [0x00ab, 0x00b1],
  [0x00b4, 0x00b4],
  [0x00b6, 0x00b8],
  [0x00bb, 0x00bb],
  [0x00bf, 0x00bf],
  [0x060c, 0x060c],
  [0x061b, 0x061b],
  [0x061f, 0x061f],
  [0x066a, 0x066d],
  [0x06d4, 0x06d4],
  [0x1680, 0x1680],
  [0x2000, 0x200b],
  [0x200e, 0x206f],
  [0x2e00, 0x2e7f],
  [0x3000, 0x3004],
  [0x3008, 0x303a],
  [0x303d, 0x303f],
  [0xfe10, 0xfe1f],
  [0xfe30, 0xfe4f],
  [0xff01, 0xff0f],
  [0xff1a, 0xff20],
  [0xff3b, 0xff40],
  [0xff5b, 0xff65],
];

/** In ASCII, all but letters, digits, `+` and `&`; beyond it, `SEPARATORS`. */
function isSeparator(char: string): boolean {
  const code = char.codePointAt(0) ?? 0;
  if (code < 0x80) return !/[a-z0-9+&]/.test(char);
  return SEPARATORS.some(([first, last]) => code >= first && code <= last);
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
