import type { Account } from "@/lib/types";

/**
 * Normalize an account identifier or label for comparison: case-insensitive,
 * trimmed, with runs of whitespace collapsed.
 */
function normalizeAccountKey(value: string): string {
  return value
    .toLowerCase()
    .replace(/[\u2018\u2019\u02bc]/g, "'")
    .trim()
    .replace(/\s+/g, " ");
}

/**
 * An account number with every space removed, so a number saved in groups
 * ("DE89 3704 0044 0532 0130 00") matches the run-together form a bank
 * export uses ("DE89370400440532013000").
 */
function compactAccountNumber(value: string): string {
  return value.toLowerCase().replace(/\s+/g, "");
}

/**
 * Index accounts by the values a CSV is likely to carry: the account id, its
 * name, and its account number, plus the number without spaces in a separate
 * index. A key claimed by more than one account resolves to `null` so an
 * ambiguous CSV value is never auto-assigned.
 */
function buildAccountIndexes(accounts: readonly Account[]) {
  const byLabel = new Map<string, string | null>();
  const byCompactNumber = new Map<string, string | null>();

  const add = (index: Map<string, string | null>, key: string, accountId: string) => {
    if (!key) return;
    const existing = index.get(key);
    if (existing === undefined) {
      index.set(key, accountId);
    } else if (existing !== accountId) {
      index.set(key, null);
    }
  };

  for (const account of accounts) {
    add(byLabel, normalizeAccountKey(account.id), account.id);
    add(byLabel, normalizeAccountKey(account.name), account.id);
    if (account.accountNumber) {
      add(byLabel, normalizeAccountKey(account.accountNumber), account.id);
      add(byCompactNumber, compactAccountNumber(account.accountNumber), account.id);
    }
  }

  return { byLabel, byCompactNumber };
}

/**
 * Collect the distinct, non-blank account values a CSV column holds. Fallback
 * column arrays resolve to the first non-blank value in the row, and of two
 * columns with the same name the last is read, matching how mapped values are
 * read elsewhere in the wizard.
 */
export function collectCsvAccountValues(
  rows: readonly string[][],
  headers: readonly string[],
  fieldMapping: string | string[] | undefined,
): string[] {
  if (!fieldMapping) return [];

  const mappedHeaders = Array.isArray(fieldMapping) ? fieldMapping : [fieldMapping];
  const indices = mappedHeaders
    .map((header) => headers.lastIndexOf(header))
    .filter((index) => index !== -1);
  if (indices.length === 0) return [];

  const values = new Set<string>();
  for (const row of rows) {
    for (const index of indices) {
      const value = row[index]?.trim();
      if (value) {
        values.add(value);
        break;
      }
    }
  }

  return Array.from(values);
}

/**
 * Resolve CSV account values against existing accounts, the way column headers
 * are auto-mapped to fields. Values already mapped keep their assignment, so a
 * user's choice always wins over an automatic match.
 */
export function autoMatchAccountMappings(
  csvAccountValues: readonly string[],
  accounts: readonly Account[],
  accountMappings: Record<string, string> = {},
): Record<string, string> {
  if (csvAccountValues.length === 0 || accounts.length === 0) return accountMappings;

  const { byLabel, byCompactNumber } = buildAccountIndexes(accounts);
  const matched: Record<string, string> = {};

  for (const rawValue of csvAccountValues) {
    const value = rawValue.trim();
    if (!value || accountMappings[value]) continue;

    // Names, ids and numbers as written first; a number spaced differently
    // only when nothing matched (an ambiguous value stays unassigned).
    const key = normalizeAccountKey(value);
    const accountId = byLabel.has(key)
      ? byLabel.get(key)
      : byCompactNumber.get(compactAccountNumber(value));
    if (accountId) {
      matched[value] = accountId;
    }
  }

  if (Object.keys(matched).length === 0) return accountMappings;
  return { ...accountMappings, ...matched };
}

/**
 * Where a CSV's accounts go when nothing else says: as matched above, and a
 * file that names a single unknown account goes to the account the import is
 * for. A file of several accounts leaves the unknown ones to the user.
 */
export function assignCsvAccounts(
  csvAccountValues: readonly string[],
  accounts: readonly Account[],
  accountMappings: Record<string, string>,
  selectedAccountId: string,
): Record<string, string> {
  const matched = autoMatchAccountMappings(csvAccountValues, accounts, accountMappings);
  const [onlyValue] = csvAccountValues;
  if (csvAccountValues.length !== 1 || matched[onlyValue]) return matched;
  // Until the accounts load, a match that would win can't be ruled out.
  if (!accounts.some((account) => account.id === selectedAccountId)) return matched;
  // A choice saved in lower case counts too, as when the import reads it.
  return { ...matched, [onlyValue]: matched[onlyValue.toLowerCase()] || selectedAccountId };
}

/**
 * The account mappings a template keeps. "" maps the rows that name no account
 * to the account of the import the template was saved in: it belongs to that
 * import, so an import into another account must not inherit it.
 */
export function templateAccountMappings(
  accountMappings: Record<string, string> | undefined,
): Record<string, string> {
  return Object.fromEntries(
    Object.entries(accountMappings ?? {}).filter(([value]) => value !== ""),
  );
}
