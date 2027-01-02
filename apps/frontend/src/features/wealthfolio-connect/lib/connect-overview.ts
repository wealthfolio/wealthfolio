import type { Account, TrackingMode } from "@/lib/types";
import type {
  BrokerAccount,
  BrokerConnection,
  BrokerSyncState,
  ImportRun,
  PendingBrokerRelink,
} from "../types";
import { accountsToReview } from "./account-review";
import { getSpecificBrokerSyncIssueMessage } from "./broker-sync-messages";
import { hasReviewableActivityWarnings } from "./import-run-review";

export type BrokerAccountState =
  | "syncing"
  | "waiting"
  | "excluded"
  | "needsSetup"
  | "needsReview"
  | "failed";

/** Ordered by urgency; brokerage rows sort by this list. */
export const BROKERAGE_STATES = [
  "reconnect",
  "failed",
  "needsReview",
  "needsSetup",
  "waiting",
  "ok",
  "inactive",
] as const;
export type BrokerageState = (typeof BROKERAGE_STATES)[number];

export interface BrokerageAccountRow {
  account: BrokerAccount;
  localAccount?: Account;
  state: BrokerAccountState;
}

export interface BrokerageRow {
  connection: BrokerConnection;
  name: string;
  accounts: BrokerageAccountRow[];
  syncEnabledCount: number;
  state: BrokerageState;
}

export type AttentionItem =
  | { kind: "reconnect"; key: string; name: string; accountCount: number }
  | {
      kind: "failed";
      key: string;
      accountId: string;
      name: string;
      brokerage?: string;
      /** Specific explanation of a partial failure, when the backend reported one. */
      issueMessage: string | null;
    }
  | {
      kind: "needsReview";
      key: string;
      accountId: string;
      name: string;
      brokerage?: string;
      issueMessage: string | null;
      reviewCount: number;
    }
  | {
      kind: "possibleDuplicates";
      key: string;
      accountId: string;
      name: string;
      brokerage?: string;
      count: number;
    }
  | { kind: "relink"; key: string; pendingRelinks: PendingBrokerRelink[] }
  | { kind: "setup"; key: string; accounts: Account[] };

export function isConnectionBroken(connection: BrokerConnection): boolean {
  return connection.status !== "connected" || !!connection.disabled;
}

export function getConnectionName(connection: BrokerConnection, fallback: string): string {
  return (
    connection.brokerage?.display_name || connection.brokerage?.name || connection.name || fallback
  );
}

/** Fallback check when broker inventory is not loaded (e.g. global nav sync status). */
function isPreparingSyncState(syncState?: BrokerSyncState | null): boolean {
  if (!syncState || syncState.syncStatus !== "NEEDS_REVIEW") return false;
  const normalized = syncState.lastError?.toLowerCase() ?? "";
  return normalized.includes("still preparing");
}

/**
 * Whether the brokerage is still preparing initial data that this account's sync reads, so a
 * NEEDS_REVIEW state only means "not yet". Transactions mode never reads holdings.
 * Prefers `sync_status.*.initial_sync_completed === false` over matching error text.
 */
export function isBrokerAccountPreparing(
  brokerAccount?: BrokerAccount | null,
  syncState?: BrokerSyncState | null,
  trackingMode?: TrackingMode,
): boolean {
  const txInit = brokerAccount?.sync_status?.transactions?.initial_sync_completed;
  const holdingsInit =
    trackingMode === "TRANSACTIONS"
      ? undefined
      : brokerAccount?.sync_status?.holdings?.initial_sync_completed;
  if (txInit === false || holdingsInit === false) {
    return true;
  }
  if (txInit === true || holdingsInit === true) {
    return false;
  }
  return isPreparingSyncState(syncState);
}

/** Holdings mode shows positions as soon as they arrive; transactions are only a reference. */
function hasHoldingsBeforeTransactions(account: BrokerAccount, trackingMode?: TrackingMode) {
  return (
    trackingMode === "HOLDINGS" &&
    account.sync_status?.transactions?.initial_sync_completed === false &&
    account.sync_status.holdings?.initial_sync_completed !== false
  );
}

function accountState(
  account: BrokerAccount,
  localAccount: Account | undefined,
  syncState: BrokerSyncState | undefined,
  isPendingRelink = false,
): BrokerAccountState {
  if (!account.sync_enabled) return "excluded";
  if (isPendingRelink) return "needsSetup";
  if (localAccount?.trackingMode === "NOT_SET") return "needsSetup";
  if (syncState?.syncStatus === "FAILED") return "failed";
  if (isBrokerAccountPreparing(account, syncState, localAccount?.trackingMode)) {
    return hasHoldingsBeforeTransactions(account, localAccount?.trackingMode)
      ? "syncing"
      : "waiting";
  }
  if (syncState?.syncStatus === "NEEDS_REVIEW") return "needsReview";
  return "syncing";
}

function brokerageState(
  connection: BrokerConnection,
  accounts: BrokerageAccountRow[],
): BrokerageState {
  if (isConnectionBroken(connection)) return "reconnect";
  const states = new Set(accounts.map((a) => a.state));
  if (states.has("failed")) return "failed";
  if (states.has("needsReview")) return "needsReview";
  if (states.has("needsSetup")) return "needsSetup";
  if (states.has("waiting")) return "waiting";
  return accounts.some((a) => a.state !== "excluded") ? "ok" : "inactive";
}

/** Brokerages with their accounts, most urgent first, then by name. */
export function buildBrokerageRows(
  connections: BrokerConnection[],
  brokerAccounts: BrokerAccount[],
  localAccounts: Account[],
  syncStates: BrokerSyncState[],
  unknownName: string,
  pendingRelinks: PendingBrokerRelink[] = [],
): BrokerageRow[] {
  const localByProviderId = new Map(
    localAccounts.filter((a) => a.providerAccountId).map((a) => [a.providerAccountId, a]),
  );
  const stateByAccountId = new Map(syncStates.map((s) => [s.accountId, s]));
  const pendingRelinkIds = new Set(pendingRelinks.map((item) => item.providerAccountId));

  return connections
    .map((connection) => {
      const accounts = brokerAccounts
        .filter((a) => a.brokerage_authorization === connection.id)
        .map((account) => {
          const localAccount = account.id ? localByProviderId.get(account.id) : undefined;
          const syncState = localAccount ? stateByAccountId.get(localAccount.id) : undefined;
          const isPendingRelink = Boolean(account.id && pendingRelinkIds.has(account.id));
          return {
            account,
            localAccount,
            state: accountState(account, localAccount, syncState, isPendingRelink),
          };
        });
      return {
        connection,
        name: getConnectionName(connection, unknownName),
        accounts,
        syncEnabledCount: accounts.filter((a) => a.account.sync_enabled).length,
        state: brokerageState(connection, accounts),
      };
    })
    .sort(
      (a, b) =>
        BROKERAGE_STATES.indexOf(a.state) - BROKERAGE_STATES.indexOf(b.state) ||
        a.name.localeCompare(b.name),
    );
}

/**
 * One item per problem, each with a single remedy. Account issues under a broken
 * connection fold into its reconnect item, since reconnecting is the fix.
 */
export function buildAttentionItems(
  rows: BrokerageRow[],
  syncStates: BrokerSyncState[],
  localAccounts: Account[],
  recentRuns: ImportRun[],
  pendingRelinks: PendingBrokerRelink[] = [],
  possibleDuplicateCounts: Record<string, number> = {},
): AttentionItem[] {
  const items: AttentionItem[] = [];
  const brokenAccountIds = new Set<string>();
  const brokerAccountByLocalId = new Map<string, BrokerAccount>();
  const brokerageByAccountId = new Map<string, string>();

  for (const row of rows) {
    for (const { account, localAccount } of row.accounts) {
      if (!localAccount) continue;
      brokerageByAccountId.set(localAccount.id, row.name);
      if (row.state === "reconnect") brokenAccountIds.add(localAccount.id);
      brokerAccountByLocalId.set(localAccount.id, account);
    }
    if (row.state === "reconnect") {
      items.push({
        kind: "reconnect",
        key: `connection:${row.connection.id}`,
        name: row.name,
        accountCount: row.syncEnabledCount,
      });
    }
  }

  const accountById = new Map(localAccounts.map((a) => [a.id, a]));
  for (const state of syncStates) {
    if (brokenAccountIds.has(state.accountId)) continue;
    const name = accountById.get(state.accountId)?.name ?? state.accountId;
    const brokerage = brokerageByAccountId.get(state.accountId);
    const issueMessage = getSpecificBrokerSyncIssueMessage(state.lastError);
    if (state.syncStatus === "FAILED") {
      items.push({
        kind: "failed",
        key: `account:${state.accountId}`,
        accountId: state.accountId,
        name,
        brokerage,
        issueMessage,
      });
    } else if (state.syncStatus === "NEEDS_REVIEW") {
      // Only the state's own run explains it. Deferred or failed reference syncs have
      // no run, and an older run's warnings would show a stale count and Review link.
      const ownRun = state.lastRunId
        ? recentRuns.find((run) => run.id === state.lastRunId)
        : undefined;
      const warnings = ownRun?.summary?.warnings ?? 0;
      const reviewCount = hasReviewableActivityWarnings(warnings) ? warnings : 0;

      // Broker still preparing initial data is neutral ("Waiting for {broker}"), not a warning.
      const isPreparing = isBrokerAccountPreparing(
        brokerAccountByLocalId.get(state.accountId),
        state,
        accountById.get(state.accountId)?.trackingMode,
      );
      if (isPreparing && reviewCount === 0) continue;

      // If all warnings on this account are unresolved possible duplicates, avoid
      // duplicating the dedicated possible-duplicates item below.
      const duplicateCount = possibleDuplicateCounts[state.accountId] ?? 0;
      if (duplicateCount > 0 && !issueMessage && reviewCount <= duplicateCount) continue;

      items.push({
        kind: "needsReview",
        key: `account:${state.accountId}`,
        accountId: state.accountId,
        name,
        brokerage,
        issueMessage,
        reviewCount,
      });
    }
  }

  const duplicateEntries = Object.entries(possibleDuplicateCounts)
    .filter(([, count]) => count > 0)
    .map(([accountId, count]) => ({
      accountId,
      count,
      name: accountById.get(accountId)?.name ?? accountId,
      brokerage: brokerageByAccountId.get(accountId),
    }))
    .sort((a, b) => a.name.localeCompare(b.name));

  for (const dup of duplicateEntries) {
    items.push({
      kind: "possibleDuplicates",
      key: `duplicates:${dup.accountId}`,
      accountId: dup.accountId,
      name: dup.name,
      brokerage: dup.brokerage,
      count: dup.count,
    });
  }

  if (pendingRelinks.length > 0) {
    items.push({ kind: "relink", key: "relink", pendingRelinks });
  }

  const needsSetup = accountsToReview(localAccounts);
  if (needsSetup.length > 0) items.push({ kind: "setup", key: "setup", accounts: needsSetup });

  return items;
}

const COMPLETED_SYNC_STATUSES = new Set<BrokerSyncState["syncStatus"]>(["IDLE", "NEEDS_REVIEW"]);
const COMPLETED_RUN_STATUSES = new Set<ImportRun["status"]>(["APPLIED", "NEEDS_REVIEW"]);

/**
 * Wall-clock time of the latest completed broker sync. The backend stores no such time:
 * lastSuccessfulAt is the provider's data date. A state written on completion (IDLE or
 * NEEDS_REVIEW) has updatedAt set to when that sync finished; failed and running states
 * are skipped. Runs count once they completed.
 */
export function getLastBrokerSyncAt(
  syncStates: BrokerSyncState[],
  recentRuns: ImportRun[],
): Date | null {
  const times = [
    ...syncStates.filter((s) => COMPLETED_SYNC_STATUSES.has(s.syncStatus)).map((s) => s.updatedAt),
    ...recentRuns
      .filter((r) => COMPLETED_RUN_STATUSES.has(r.status))
      .map((r) => r.finishedAt ?? r.startedAt),
  ]
    .map((value) => (value ? new Date(value).getTime() : NaN))
    .filter(Number.isFinite);
  return times.length ? new Date(Math.max(...times)) : null;
}
