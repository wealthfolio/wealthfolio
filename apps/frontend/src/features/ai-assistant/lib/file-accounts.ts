import type { Account } from "@/lib/types";
import {
  autoMatchAccountMappings,
  collectCsvAccountValues,
} from "@/pages/activity/import/utils/account-matching";

/** An account the file names, or "" for its rows that name none. */
export interface FileAccount {
  reference: string;
  count: number;
}

/** Where each of the file's accounts goes: an account id, or `DONT_IMPORT`. */
export type AccountChoices = Record<string, string>;

/** Leaves the rows of one of the file's accounts out of the import. */
export const DONT_IMPORT = "__dont_import__";

/** The accounts the file's rows name, in file order. */
export function readFileAccounts(
  rows: readonly string[][],
  headers: readonly string[],
  accountColumn: string | string[] | undefined,
): FileAccount[] {
  const counts = new Map<string, number>();
  for (const row of rows) {
    const reference = collectCsvAccountValues([row], headers, accountColumn)[0] ?? "";
    // A single cell is a note, such as an export's "As of" line, not an activity.
    if (!reference && row.filter((cell) => cell.trim()).length < 2) continue;
    counts.set(reference, (counts.get(reference) ?? 0) + 1);
  }
  if (counts.size === 0) counts.set("", rows.length);
  return Array.from(counts, ([reference, count]) => ({ reference, count }));
}

/**
 * The choices already known: an earlier or matching account, and the account
 * the import is for when the rows name none or the file names only one.
 */
export function matchFileAccounts(
  fileAccounts: readonly FileAccount[],
  accounts: readonly Account[],
  accountMappings: Record<string, string>,
  defaultAccountId: string,
): AccountChoices {
  const named = fileAccounts.map(({ reference }) => reference).filter(Boolean);
  const matched = autoMatchAccountMappings(named, accounts, accountMappings);
  const accountIds = new Set(accounts.map((account) => account.id));
  const choices: AccountChoices = {};
  for (const { reference } of fileAccounts) {
    const match = matched[reference] ?? matched[reference.toLowerCase()];
    if (reference && accountIds.has(match)) {
      choices[reference] = match;
    } else if (defaultAccountId && (!reference || named.length === 1)) {
      choices[reference] = defaultAccountId;
    }
  }
  return choices;
}

/** The accounts the choices import into. */
export function chosenAccountIds(choices: AccountChoices): string[] {
  return [...new Set(Object.values(choices))].filter((id) => id !== DONT_IMPORT);
}

/** Whether every account in the file has a choice, and at least one is imported. */
export function accountsChosen(
  fileAccounts: readonly FileAccount[],
  choices: AccountChoices,
): boolean {
  return (
    fileAccounts.every(({ reference }) => Boolean(choices[reference])) &&
    chosenAccountIds(choices).length > 0
  );
}
