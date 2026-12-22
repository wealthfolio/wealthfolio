import type { Account } from "@/lib/types";

/** What lists of accounts group them by. */
export type AccountGrouping = "group" | "institution" | "none";

export interface AccountGroup {
  /** Differs between groups, and between a group and an institution of one name. */
  key: string;
  name: string;
}

/** The group an account belongs to, or null when it stands on its own. */
export function accountGroupOf(
  account: Pick<Account, "group" | "platformId">,
  grouping: AccountGrouping,
  institutionNames: ReadonlyMap<string, string>,
): AccountGroup | null {
  if (grouping === "group") {
    const name = account.group?.trim();
    return name ? { key: `grp:${name}`, name } : null;
  }
  if (grouping === "institution" && account.platformId) {
    const id = account.platformId;
    return { key: `inst:${id}`, name: institutionNames.get(id) ?? id };
  }
  return null;
}
