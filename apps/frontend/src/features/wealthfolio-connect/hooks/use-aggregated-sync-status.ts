import { useMemo } from "react";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";
import { getLastBrokerSyncAt } from "../lib/connect-overview";
import { hasBrokerSync, isSubscriptionStatusActive } from "../lib/plan-capabilities";
import { doesBrokerReadinessNeedAttention, useBrokerReadiness } from "./use-broker-readiness";
import { useSyncStates } from "./use-sync-states";
import type { AggregatedSyncStatus, BrokerSyncState } from "../types";

/**
 * Determines the aggregated sync status from individual broker sync states.
 * Priority: running > needs_review > failed > idle
 */
function determineAggregatedStatus(
  isConnected: boolean,
  hasSubscription: boolean,
  syncStates: BrokerSyncState[],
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

  // Check for needs_review state
  if (syncStates.some((s) => s.syncStatus === "NEEDS_REVIEW")) {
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
  const { data: brokerReadiness } = useBrokerReadiness({
    enabled: isEnabled && isConnected && showBrokerSync,
  });
  const readinessNeedsAttention = doesBrokerReadinessNeedAttention(brokerReadiness);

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
    const syncStatus = determineAggregatedStatus(isConnected, hasSubscription, syncStates);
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

  // Count of accounts with issues
  const issueCount = useMemo(() => {
    if (!showBrokerSync) return 0;
    return syncStates.filter((s) => s.syncStatus === "NEEDS_REVIEW" || s.syncStatus === "FAILED")
      .length;
  }, [showBrokerSync, syncStates]);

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
