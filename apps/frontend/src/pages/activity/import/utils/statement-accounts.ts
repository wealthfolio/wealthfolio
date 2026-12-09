import { ImportFormat } from "@/lib/constants";
import type { Account, ImportMappingData } from "@/lib/types";
import { autoMatchAccountMappings } from "./account-matching";
import { createDefaultActivityMapping } from "./default-activity-template";

/**
 * The account column of the table the parse returns for an OFX statement
 * (`INSPECTION_HEADERS` in `crates/statement-import/src/ofx.rs`).
 */
export const OFX_ACCOUNT_COLUMN = "ACCTID";

export interface StatementAccount {
  /** The account number as the statement writes it. */
  reference: string;
  transactionCount: number;
}

/** The statement's accounts in file order, with how many transactions each has. */
export function statementAccounts(headers: string[], rows: string[][]): StatementAccount[] {
  const column = headers.indexOf(OFX_ACCOUNT_COLUMN);
  if (column === -1) return [];
  const counts = new Map<string, number>();
  for (const row of rows) {
    const reference = row[column]?.trim();
    if (!reference) continue;
    counts.set(reference, (counts.get(reference) ?? 0) + 1);
  }
  return Array.from(counts, ([reference, transactionCount]) => ({ reference, transactionCount }));
}

/**
 * The mapping an OFX statement imports with. Its columns are fixed, so only
 * the accounts are assigned: a statement of one account goes to the account
 * chosen in Upload; otherwise accounts match by number or an earlier choice.
 */
export function buildStatementMapping(
  accounts: StatementAccount[],
  selectedAccountId: string,
  existingAccounts: readonly Account[],
  existing: ImportMappingData | null,
): ImportMappingData {
  const references = accounts.map((account) => account.reference);
  const existingMappings = existing?.accountMappings ?? {};
  const accountMappings =
    references.length === 1 && selectedAccountId
      ? { ...existingMappings, [references[0]]: selectedAccountId }
      : autoMatchAccountMappings(references, existingAccounts, existingMappings);
  return {
    ...createDefaultActivityMapping(selectedAccountId),
    fieldMappings: { [ImportFormat.ACCOUNT]: OFX_ACCOUNT_COLUMN },
    accountMappings,
  };
}

/** Whether a statement account imports into an existing account. */
export function statementAccountResolved(
  reference: string,
  accountMappings: Record<string, string> | undefined,
  validAccountIds: ReadonlySet<string>,
): boolean {
  return validAccountIds.has(accountMappings?.[reference] || reference);
}

/** Whether every account in the statement imports into an existing account. */
export function statementAccountsResolved(
  accounts: StatementAccount[],
  accountMappings: Record<string, string> | undefined,
  validAccountIds: ReadonlySet<string>,
): boolean {
  return (
    accounts.length > 0 &&
    accounts.every(({ reference }) =>
      statementAccountResolved(reference, accountMappings, validAccountIds),
    )
  );
}
