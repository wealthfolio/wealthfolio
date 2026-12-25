import i18n from "i18next";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { FixAction, HealthConfig, HealthStatus } from "@/lib/types";
import {
  dismissHealthIssue,
  executeHealthFix,
  getHealthConfig,
  getHealthStatus,
  restoreHealthIssue,
  runHealthChecks,
  updateHealthConfig,
} from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";
import { useAuth } from "@/context/auth-context";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useCallback } from "react";

/**
 * Hook for fetching health status.
 */
export function useHealthStatus() {
  const { isAuthenticated, statusLoading } = useAuth();

  return useQuery<HealthStatus, Error>({
    queryKey: [QueryKeys.HEALTH_STATUS],
    queryFn: getHealthStatus,
    enabled: !statusLoading && isAuthenticated,
    staleTime: 1000 * 60 * 5, // 5 minutes
  });
}

/**
 * Hook for running health checks.
 */
export function useRunHealthChecks() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: runHealthChecks,
    onSuccess: (data: HealthStatus) => {
      queryClient.setQueryData([QueryKeys.HEALTH_STATUS], data);
      const issueCount = data.issues?.length ?? 0;
      if (issueCount === 0) {
        toast.success(i18n.t("common:notifications.all_checks_passed"), {
          description: i18n.t("common:notifications.no_issues_found"),
        });
      } else {
        toast.error(i18n.t("common:notifications.issues_found", { count: issueCount }), {
          description: i18n.t("common:notifications.review_the_details_in_the_health_center"),
        });
      }
    },
    onError: (error: Error) => {
      toast.error(i18n.t("common:notifications.health_check_failed"), {
        description: error.message,
      });
    },
  });
}

/**
 * Starts a fresh check into the status query, without a toast: the Data health
 * page, opened alongside, shows the result or the failure.
 */
export function useRefreshHealthStatus() {
  const queryClient = useQueryClient();
  return useCallback(
    () =>
      queryClient.prefetchQuery({
        queryKey: [QueryKeys.HEALTH_STATUS],
        queryFn: runHealthChecks,
        staleTime: 0,
      }),
    [queryClient],
  );
}

/**
 * Hook for dismissing a health issue.
 */
export function useDismissHealthIssue() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: ({ issueId, dataHash }: { issueId: string; dataHash: string }) =>
      dismissHealthIssue(issueId, dataHash),
    onSuccess: (_data, { issueId }) => {
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HEALTH_STATUS] });
      toast.success(i18n.t("common:notifications.issue_dismissed"), {
        action: {
          label: i18n.t("health:actions.undo"),
          onClick: () => {
            restoreHealthIssue(issueId).then(
              () => queryClient.invalidateQueries({ queryKey: [QueryKeys.HEALTH_STATUS] }),
              (error: Error) =>
                toast.error(i18n.t("common:notifications.failed_to_restore_issue"), {
                  description: error.message,
                }),
            );
          },
        },
      });
    },
    onError: (error: Error) => {
      toast.error(i18n.t("common:notifications.failed_to_dismiss_issue"), {
        description: error.message,
      });
    },
  });
}

/**
 * Hook for restoring a dismissed health issue.
 */
export function useRestoreHealthIssue() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: restoreHealthIssue,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HEALTH_STATUS] });
      toast.success(i18n.t("common:notifications.issue_restored"));
    },
    onError: (error: Error) => {
      toast.error(i18n.t("common:notifications.failed_to_restore_issue"), {
        description: error.message,
      });
    },
  });
}

/**
 * Hook for executing a fix action.
 */
export function useExecuteHealthFix() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: async (action: FixAction) => {
      // Execute the fix
      await executeHealthFix(action);
      if (action.id === "rebuild_account_history") {
        return { status: undefined, actionId: action.id };
      }
      // Run health checks to get fresh status
      const status = await runHealthChecks();
      return { status, actionId: action.id };
    },
    onSuccess: ({ status, actionId }) => {
      // Update health status with fresh data from health checks
      if (status) {
        queryClient.setQueryData([QueryKeys.HEALTH_STATUS], status);
      }
      // Invalidate holdings so related pages refresh
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.PORTFOLIO_ALLOCATIONS] });
      if (actionId === "merge_split_asset") {
        // A merge moves activities, quotes and classifications between assets.
        for (const key of [
          QueryKeys.ASSETS,
          QueryKeys.ASSET_DATA,
          QueryKeys.ACTIVITIES,
          QueryKeys.QUOTE_HISTORY,
          QueryKeys.ASSET_TAXONOMY_ASSIGNMENTS,
        ]) {
          queryClient.invalidateQueries({ queryKey: [key] });
        }
      }
      // This fix edits transactions: refresh everything, as activity edits do
      if (actionId === "match_option_expiry_contracts") {
        queryClient.invalidateQueries();
      }
      // Skip toast for sync actions — global event listeners handle feedback
      if (actionId === "rebuild_account_history") {
        toast.success(i18n.t("common:notifications.history_rebuild_started"), {
          description: i18n.t("common:notifications.health_refresh_after_recalculation"),
        });
      } else if (actionId !== "sync_prices" && actionId !== "retry_sync") {
        toast.success(i18n.t("common:notifications.fix_applied_successfully"));
      }
    },
    onError: (error: Error, action) => {
      if (action.id === "sync_prices" || action.id === "retry_sync") {
        toast.error(i18n.t("common:globalEvents.marketSyncFailed"), {
          id: "market-sync-error",
          description: i18n.t("common:globalEvents.errorTryAgainLater", { error: error.message }),
        });
      } else {
        toast.error(i18n.t("common:notifications.fix_failed"), { description: error.message });
      }
    },
  });
}

/**
 * Hook for fetching health configuration.
 */
export function useHealthConfig() {
  const { isAuthenticated, statusLoading } = useAuth();

  return useQuery<HealthConfig, Error>({
    queryKey: [QueryKeys.HEALTH_CONFIG],
    queryFn: getHealthConfig,
    enabled: !statusLoading && isAuthenticated,
  });
}

/**
 * Hook for updating health configuration.
 */
export function useUpdateHealthConfig() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: updateHealthConfig,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HEALTH_CONFIG] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.HEALTH_STATUS] });
      toast.success(i18n.t("common:notifications.configuration_updated"));
    },
    onError: (error: Error) => {
      toast.error(i18n.t("common:notifications.failed_to_update_configuration"), {
        description: error.message,
      });
    },
  });
}
