import type { Account } from "@/lib/types";

/**
 * Key broker sync sets in the metadata of an account it creates, until the user
 * has reviewed it. Same value as `PENDING_REVIEW_META_KEY` in `crates/connect`.
 */
const PENDING_REVIEW_META_KEY = "pending_review";

/** Institution name and connection id broker sync stores in the metadata of an account it creates. */
const INSTITUTION_NAME_META_KEY = "institution_name";
const CONNECTION_ID_META_KEY = "brokerage_authorization";

/** Page listing the synced accounts the user still has to review. */
export const REVIEW_ACCOUNTS_URL = "/connect/review";

/** Id of the toast announcing new accounts, so finishing the review can close it. */
export const NEW_ACCOUNTS_TOAST_ID = "new-accounts";

/** Pages where the user is looking at their connections, so new accounts open the review. */
const CONNECT_PAGE_PATHS = new Set(["/connect", "/settings/connect"]);

/**
 * What a sync that created accounts does for a user on this path: open the review
 * from a Connect page, nothing on the review itself, and a toast anywhere else.
 */
export function newAccountsNotice(pathname: string): "open" | "none" | "toast" {
  const path = pathname.replace(/\/+$/, "");
  if (CONNECT_PAGE_PATHS.has(path)) return "open";
  return path === REVIEW_ACCOUNTS_URL ? "none" : "toast";
}

function parseMeta(meta: string | null | undefined): Record<string, unknown> | null {
  if (!meta) return null;
  try {
    const parsed: unknown = JSON.parse(meta);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/** Whether broker sync created this account and the user has not reviewed it yet. */
export function isPendingReview(account: Pick<Account, "meta">): boolean {
  return parseMeta(account.meta)?.[PENDING_REVIEW_META_KEY] === true;
}

/** The account's metadata without the review mark; every other key is kept. */
export function clearPendingReview(meta: string | null | undefined): string | undefined {
  const parsed = parseMeta(meta);
  if (!parsed || !(PENDING_REVIEW_META_KEY in parsed)) return meta ?? undefined;
  const { [PENDING_REVIEW_META_KEY]: _, ...rest } = parsed;
  return JSON.stringify(rest);
}

/** The institution a synced account comes from, when broker sync recorded one. */
export function institutionName(account: Pick<Account, "meta">): string | undefined {
  const name = parseMeta(account.meta)?.[INSTITUTION_NAME_META_KEY];
  return typeof name === "string" && name.trim() ? name : undefined;
}

/** Id of the broker connection a synced account came through, when broker sync recorded one. */
export function connectionId(account: Pick<Account, "meta">): string | undefined {
  const id = parseMeta(account.meta)?.[CONNECTION_ID_META_KEY];
  return typeof id === "string" && id ? id : undefined;
}

/** Synced accounts the user still has to look at: no tracking mode yet, or not reviewed. */
export function accountsToReview(localAccounts: Account[]): Account[] {
  return localAccounts.filter(
    (account) =>
      account.providerAccountId && (account.trackingMode === "NOT_SET" || isPendingReview(account)),
  );
}
