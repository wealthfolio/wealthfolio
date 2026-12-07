import { PORTFOLIO_SCOPE_ID } from "@/lib/constants";
import type { TrackedItem } from "@/lib/types";

const LEGACY_PORTFOLIO_ACCOUNT_ID = "TOTAL";

export const ALL_PORTFOLIO_ITEM: TrackedItem = {
  id: PORTFOLIO_SCOPE_ID,
  type: "account",
  name: "All Portfolio",
  accountScope: { type: "all" },
};

export function migratePerformanceSelectedItemId(itemId: string | null): string | null {
  return itemId === LEGACY_PORTFOLIO_ACCOUNT_ID ? PORTFOLIO_SCOPE_ID : itemId;
}

export function migratePerformanceSelectedItems(items: TrackedItem[]): TrackedItem[] {
  let changed = false;

  const migrated = items.map((item) => {
    if (
      item.type === "account" &&
      (item.id === LEGACY_PORTFOLIO_ACCOUNT_ID || item.id === PORTFOLIO_SCOPE_ID)
    ) {
      changed =
        changed ||
        item.id !== ALL_PORTFOLIO_ITEM.id ||
        item.name !== ALL_PORTFOLIO_ITEM.name ||
        item.accountScope?.type !== "all";
      return ALL_PORTFOLIO_ITEM;
    }

    return item;
  });

  return changed ? migrated : items;
}

/** Drop comparisons with deleted members without silently changing their scope. */
export function prunePerformanceSelectedItems(
  items: TrackedItem[],
  knownAccountIds: ReadonlySet<string>,
): TrackedItem[] {
  const next = items.filter((item) => {
    if (item.type !== "account" || item.id === PORTFOLIO_SCOPE_ID) return true;
    const scope = item.accountScope;
    // Portfolio membership is resolved by the backend, rather than saved here.
    if (scope?.type === "all" || scope?.type === "portfolio") return true;
    if (scope?.type === "accounts") {
      return scope.accountIds.length > 0 && scope.accountIds.every((id) => knownAccountIds.has(id));
    }
    return knownAccountIds.has(scope?.type === "account" ? scope.accountId : item.id);
  });
  if (next.length === items.length) return items;
  return next.length > 0 ? next : [ALL_PORTFOLIO_ITEM];
}
