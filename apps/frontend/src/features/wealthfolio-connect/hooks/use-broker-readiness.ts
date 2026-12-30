import { isTauri, openUrlInBrowser } from "@/adapters";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useTranslation } from "react-i18next";
import {
  createBrokerPortalUrl,
  emergencyDisconnectAllBrokerages,
  getBrokerReadiness,
  removeBrokerConnection,
  updateBrokerAccountPreferences,
  upgradeBrokerVault,
} from "../services/broker-service";
import type {
  BrokerAccount,
  BrokerReadinessResponse,
  BrokerUiState,
  CreateBrokerPortalRequest,
} from "../types";

/** Used while Rust has not answered or could not: offer nothing instead of guessing. */
const UNKNOWN_BROKER_UI_STATE: BrokerUiState = {
  managedIn: "unknown",
  connectAction: "blocked",
  canManageConnections: false,
  message: "none",
  messageRequired: false,
  launchPrompt: "none",
  needsAttention: false,
};

export function getBrokerUiState(query: {
  data?: BrokerReadinessResponse | null;
  isError?: boolean;
}): BrokerUiState {
  if (query.data) return query.data.uiState;
  return query.isError
    ? { ...UNKNOWN_BROKER_UI_STATE, message: "status_unavailable" }
    : UNKNOWN_BROKER_UI_STATE;
}

export function isBrokerAccessGated(uiState: BrokerUiState): boolean {
  return uiState.managedIn === "app" && !uiState.canManageConnections && uiState.message !== "none";
}

/**
 * Avoid querying signed broker inventory endpoints before readiness confirms
 * access (e.g. brand-new v2 user before device trust setup, lost signing key,
 * or pending deletion) so Connect does not flash a false "Service unavailable".
 */
export function shouldFetchBrokerInventory(query: {
  data?: BrokerReadinessResponse | null;
  isLoading?: boolean;
  isError?: boolean;
}): boolean {
  if (query.isLoading) return false;
  const uiState = getBrokerUiState(query);
  if (uiState.managedIn === "app" && !uiState.canManageConnections) {
    const status = query.data?.status;
    return status?.vault_schema_version === 1 && status.active_connection_count > 0;
  }
  return true;
}

function isDisconnecting(data?: BrokerReadinessResponse | null): boolean {
  return data?.uiState.message === "disconnecting";
}

function isTrustLost(message: BrokerUiState["message"]): boolean {
  return (
    message === "device_revoked" || message === "key_outdated" || message === "signing_key_missing"
  );
}

export function useBrokerReadiness(options?: {
  enabled?: boolean;
  allowSilentUpgrade?: boolean;
  onSilentUpgrade?: (data: BrokerReadinessResponse) => void;
}) {
  const allowSilentUpgrade = options?.allowSilentUpgrade ?? false;
  const onSilentUpgrade = options?.onSilentUpgrade;
  const queryClient = useQueryClient();

  return useQuery<BrokerReadinessResponse, Error>({
    queryKey: [QueryKeys.BROKER_READINESS, allowSilentUpgrade],
    queryFn: async () => {
      const previous = queryClient.getQueryData<BrokerReadinessResponse>([
        QueryKeys.BROKER_READINESS,
        allowSilentUpgrade,
      ]);
      const next = await getBrokerReadiness({ allowSilentUpgrade });

      if (isTrustLost(next.uiState.message)) {
        // Drop cached remote broker inventory when this device loses trust (local SQLite accounts stay untouched).
        queryClient.removeQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
        queryClient.removeQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
      }

      const wasPendingDeletion = isDisconnecting(previous);
      const nowPendingDeletion = isDisconnecting(next);
      const deletionStatus = next.status?.deletion_status;
      if (
        wasPendingDeletion &&
        !nowPendingDeletion &&
        (deletionStatus === "confirmed" || deletionStatus === "none")
      ) {
        // Deletion finished: clear/refresh remote broker inventory (local accounts stay untouched).
        void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
        void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
      }

      if (allowSilentUpgrade && next.silentUpgradeCompleted) {
        // Cancel any in-flight non-silent readiness query so an earlier v1 response
        // cannot overwrite the cache, then seed the management cache directly.
        const upgradedReadiness = { ...next, silentUpgradeCompleted: false };
        void queryClient
          .cancelQueries({ queryKey: [QueryKeys.BROKER_READINESS, false] })
          .then(() => {
            queryClient.setQueryData([QueryKeys.BROKER_READINESS, false], upgradedReadiness);
          });
        void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
        void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
        onSilentUpgrade?.(next);
      }

      return next;
    },
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
    retry: false,
    refetchInterval: (q) => (isDisconnecting(q.state.data) ? 5_000 : false),
  });
}

export function useUpgradeBrokerVault() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: (operationId?: string) => upgradeBrokerVault(operationId),
    onSuccess: () => {
      toast.success(t("connect:security.upgradeSuccess"));
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    },
    onError: (error) => {
      const normalized = backendError(error);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown"),
      );
    },
  });
}

const PORTAL_RETURN_REFRESH_WINDOW_MS = 5 * 60 * 1000;
let stopRefreshingOnReturn: (() => void) | null = null;

/**
 * Refresh brokerages whenever the window regains focus over the next 5 minutes. Tied to the
 * window and not to a component, so it keeps working when the user opens another page before
 * coming back from the portal.
 */
function refreshBrokersOnReturn(queryClient: QueryClient) {
  stopRefreshingOnReturn?.();
  const handleReturn = () => {
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
    void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
  };
  const stop = () => {
    window.removeEventListener("focus", handleReturn);
    window.clearTimeout(timeoutId);
    stopRefreshingOnReturn = null;
  };
  const timeoutId = window.setTimeout(stop, PORTAL_RETURN_REFRESH_WINDOW_MS);
  window.addEventListener("focus", handleReturn);
  stopRefreshingOnReturn = stop;
}

/**
 * Create a signed SnapTrade Connect/Reconnect portal URL, open it in the browser,
 * provide a manual fallback toast on web in case popup blockers suppress the delayed
 * `window.open`, and refresh brokerage state whenever the window regains focus over
 * the next 5 minutes.
 */
export function useCreateBrokerPortal() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: async (request?: CreateBrokerPortalRequest) => {
      const response = await createBrokerPortalUrl(request);
      await openUrlInBrowser(response.redirectUrl);
      if (!isTauri) {
        toast.info?.(t("connect:connections.portalReadyToast"), {
          duration: 15_000,
          action: {
            label: t("connect:connections.openBrokerPortal"),
            onClick: () => void openUrlInBrowser(response.redirectUrl),
          },
        });
      }
      return response;
    },
    onSuccess: () => refreshBrokersOnReturn(queryClient),
    onError: (error) => {
      const normalized = backendError(error);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown"),
      );
    },
  });
}

export function useRemoveBrokerConnection() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: ({
      authorizationId,
      operationId,
    }: {
      authorizationId: string;
      operationId?: string;
    }) => removeBrokerConnection(authorizationId, operationId),
    onSuccess: () => {
      toast.success(t("connect:connections.disconnectSuccess"));
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.SYNCED_ACCOUNTS] });
    },
    onError: (error) => {
      const normalized = backendError(error);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown"),
      );
    },
  });
}

export function useUpdateBrokerAccountPreferences() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: ({
      accountId,
      authorizationId,
      syncEnabled,
      operationId,
    }: {
      accountId: string;
      authorizationId: string;
      syncEnabled: boolean;
      operationId?: string;
    }) => updateBrokerAccountPreferences(accountId, authorizationId, syncEnabled, operationId),
    onSuccess: (updated) => {
      queryClient.setQueryData<BrokerAccount[]>([QueryKeys.BROKER_ACCOUNTS], (prev) =>
        prev?.map((account) =>
          account.id === updated.accountId
            ? { ...account, sync_enabled: updated.syncEnabled }
            : account,
        ),
      );
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
      toast.success(
        updated.syncEnabled
          ? t("connect:accounts.syncEnabledToast")
          : t("connect:accounts.syncDisabledToast"),
      );
    },
    onError: (error) => {
      const normalized = backendError(error);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown"),
      );
    },
  });
}

export function useEmergencyDisconnectAll() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: (operationId?: string) => emergencyDisconnectAllBrokerages(operationId),
    onSuccess: (response) => {
      if (response.deletionStatus === "failed") {
        toast.error(t("connect:deletion.failedTitle"));
      } else {
        toast.success(t("connect:emergencyDisconnect.startedToast"));
      }
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    },
    onError: (error) => {
      const normalized = backendError(error);
      toast.error(
        normalized
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown"),
      );
    },
  });
}
