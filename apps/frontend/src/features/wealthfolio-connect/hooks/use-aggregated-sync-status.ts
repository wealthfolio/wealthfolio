import { QueryKeys } from "@/lib/query-keys";
import type { Account, TrackingMode } from "@/lib/types";
import { notifyManager, QueryClientContext, type QueryKey } from "@tanstack/react-query";
import { useContext, useMemo, useSyncExternalStore } from "react";
import { getLastBrokerSyncAt, isBrokerAccountPreparing } from "../lib/connect-overview";
import { hasBrokerSync, isSubscriptionStatusActive } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import type { AggregatedSyncStatus, BrokerAccount, BrokerSyncState } from "../types";
import { getBrokerUiState, useBrokerReadiness } from "./use-broker-readiness";
import { useSyncStates } from "./use-sync-states";

/**
 * Reactively reads cached query data without triggering any network request,
 * and tolerates being called outside a QueryClientProvider (e.g. unit tests).
 */
function useCachedQueryData<T>(queryKey: QueryKey): T | undefined {
  const queryClient = useContext(QueryClientContext);
  return useSyncExternalStore(
    (onStoreChange) => {
      if (!queryClient) return () => {};
      // The cache can change while another component renders; batching defers the update.
      return queryClient.getQueryCache().subscribe(notifyManager.batchCalls(onStoreChange));
    },
    () => queryClient?.getQueryData<T>(queryKey),
    () => undefined,
  );
}

interface SyncedAccountInfo {
  brokerAccount: BrokerAccount;
  trackingMode: TrackingMode;
}

/** NEEDS_REVIEW that the user can act on, not an account still waiting on its broker. */
function needsUserReview(
  state: BrokerSyncState,
  accountInfoById: Map<string, SyncedAccountInfo>,
): boolean {
  if (state.syncStatus !== "NEEDS_REVIEW") return false;
  const info = accountInfoById.get(state.accountId);
  return !isBrokerAccountPreparing(info?.brokerAccount, state, info?.trackingMode);
}

/**
 * Determines the aggregated sync status from individual broker sync states,
 * ignoring states that are merely waiting for the broker's initial data sync.
 * Priority: running > needs_review > failed > idle
 */
function determineAggregatedStatus(
  isConnected: boolean,
  hasSubscription: boolean,
  syncStates: BrokerSyncState[],
  accountInfoById: Map<string, SyncedAccountInfo>,
): AggregatedSyncStatus {
  if (!isConnected || !hasSubscription) {
    return "not_connected";
  }

  if (syncStates.length === 0) {
    return "idle";
  }

  // Check for running state first (highest priority)
  if (syncStates.some((s) => s.syncStatus === "RUNNING")) {
    return "running";
  }

  // Check for actionable needs_review state (skip accounts still waiting on broker initial sync)
  if (syncStates.some((s) => needsUserReview(s, accountInfoById))) {
    return "needs_review";
  }

  // Check for failed state
  if (syncStates.some((s) => s.syncStatus === "FAILED")) {
    return "failed";
  }

  return "idle";
}

export function useAggregatedSyncStatus() {
  const {
    isConnected,
    userInfo,
    isEnabled,
    isInitializing,
    isLoadingUserInfo,
    isSessionUnavailable,
    error,
  } = useWealthfolioConnect();
  const showBrokerSync = hasBrokerSync(userInfo);
  const { data: syncStates = [], isLoading } = useSyncStates({ enabled: showBrokerSync });
  const brokerReadinessQuery = useBrokerReadiness({
    enabled: isEnabled && isConnected && showBrokerSync,
  });
  const readinessNeedsAttention = getBrokerUiState(brokerReadinessQuery).needsAttention;

  // Read cached broker/local accounts (the key `useAccounts` stores them under) when available so we prefer
  // sync_status.*.initial_sync_completed === false over error-text fallback.
  const cachedBrokerAccounts = useCachedQueryData<BrokerAccount[]>([QueryKeys.BROKER_ACCOUNTS]);
  const cachedLocalAccounts = useCachedQueryData<Account[]>([QueryKeys.ACCOUNTS, false]);

  const accountInfoById = useMemo(() => {
    const map = new Map<string, SyncedAccountInfo>();
    if (!cachedBrokerAccounts?.length || !cachedLocalAccounts?.length) return map;
    const brokerByProviderId = new Map<string, BrokerAccount>();
    for (const ba of cachedBrokerAccounts) {
      if (ba.id) brokerByProviderId.set(ba.id, ba);
    }
    for (const local of cachedLocalAccounts) {
      if (!local.providerAccountId) continue;
      const ba = brokerByProviderId.get(local.providerAccountId);
      if (ba) map.set(local.id, { brokerAccount: ba, trackingMode: local.trackingMode });
    }
    return map;
  }, [cachedBrokerAccounts, cachedLocalAccounts]);

  // Determine if user has an active subscription
  const hasSubscription = useMemo(() => {
    return isSubscriptionStatusActive(userInfo?.team?.subscription_status);
  }, [userInfo]);

  const status = useMemo<AggregatedSyncStatus>(() => {
    if (!isEnabled) return "not_connected";
    if (isInitializing || (isConnected && isLoadingUserInfo && !userInfo)) return "restoring";
    if (isSessionUnavailable || (isConnected && !userInfo && error)) return "unavailable";
    if (!isConnected) return "not_connected";
    if (userInfo && !hasSubscription) return "subscription_required";
    if (!userInfo) return "restoring";
    if (!showBrokerSync) return "idle";
    const syncStatus = determineAggregatedStatus(
      isConnected,
      hasSubscription,
      syncStates,
      accountInfoById,
    );
    if (syncStatus === "idle" && readinessNeedsAttention) {
      return "needs_review";
    }
    return syncStatus;
  }, [
    isEnabled,
    showBrokerSync,
    isConnected,
    hasSubscription,
    userInfo,
    syncStates,
    accountInfoById,
    readinessNeedsAttention,
    isInitializing,
    isLoadingUserInfo,
    isSessionUnavailable,
    error,
  ]);

  // When sync last ran. lastSuccessfulAt is the provider's data date, which can lag by days.
  const lastSyncTime = useMemo(() => {
    if (!showBrokerSync) return null;
    return getLastBrokerSyncAt(syncStates, [])?.toISOString() ?? null;
  }, [showBrokerSync, syncStates]);

  // Check if there are any warnings or errors
  const hasIssues = status === "needs_review" || status === "failed";

  // Count of accounts with actionable issues (excluding waiting-for-broker initial sync)
  const issueCount = useMemo(() => {
    if (!showBrokerSync) return 0;
    return syncStates.filter(
      (s) => s.syncStatus === "FAILED" || needsUserReview(s, accountInfoById),
    ).length;
  }, [showBrokerSync, syncStates, accountInfoById]);

  return {
    status,
    isLoading: isLoading || status === "restoring",
    isConnected,
    hasSubscription,
    lastSyncTime,
    hasIssues,
    issueCount,
    syncStates,
  };
}
