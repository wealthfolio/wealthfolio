import { AccountPurpose } from "@/lib/constants";

/**
 * Helpers for the account `meta` JSON string. Every writer parses the existing object and
 * only touches its own key, so unrelated keys (allocation, accounting, ...) survive.
 */

/** The dashboard tabs an account can be left out of, stored in `meta.includeIn`. */
export type IncludeInTab = "investments" | "netWorth" | "spending";

/** The account purpose that says which account types each tab can count. */
export const INCLUDE_IN_PURPOSES: Record<IncludeInTab, AccountPurpose> = {
  investments: AccountPurpose.PERFORMANCE,
  netWorth: AccountPurpose.NET_WORTH,
  spending: AccountPurpose.SPENDING,
};

function parseMeta(meta?: string | null): Record<string, unknown> {
  if (!meta) return {};
  try {
    const parsed: unknown = JSON.parse(meta);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : {};
  } catch {
    return {};
  }
}

export function getCashCategoryFromMeta(meta?: string | null): string | null {
  const allocation = parseMeta(meta).allocation as Record<string, unknown> | undefined;
  return (allocation?.cashCategoryId as string) ?? null;
}

export function setCashCategoryInMeta(
  meta: string | null | undefined,
  categoryId: string | null,
): string {
  const parsed = parseMeta(meta);
  if (categoryId) {
    parsed.allocation = { cashCategoryId: categoryId };
  } else {
    delete parsed.allocation;
  }
  return JSON.stringify(parsed);
}

/** Whether a tab's "All accounts" totals count the account; without a stored choice they do. */
export function isIncludedIn(meta: string | null | undefined, tab: IncludeInTab): boolean {
  const includeIn = parseMeta(meta).includeIn as Record<string, unknown> | null | undefined;
  return includeIn?.[tab] !== false;
}

export function setIncludedInMeta(
  meta: string | null | undefined,
  tab: IncludeInTab,
  included: boolean,
): string {
  const parsed = parseMeta(meta);
  parsed.includeIn = { ...(parsed.includeIn as Record<string, unknown>), [tab]: included };
  return JSON.stringify(parsed);
}
