import type { Payee, PayeeSummary, PayeeValue } from "../types/payee";

/** In a payee filter, the transactions without a payee. */
export const NO_PAYEE_FILTER = "__none__";

/** The form payee names are compared in, as the backend compares them. */
export function normalizePayeeName(name: string): string {
  return name.trim().replace(/\s+/g, " ").toLowerCase();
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
