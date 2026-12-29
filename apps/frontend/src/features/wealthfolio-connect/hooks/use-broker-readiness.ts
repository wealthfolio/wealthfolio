import { openUrlInBrowser } from "@/adapters";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useEffect, useRef } from "react";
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
  BrokerReadiness,
  BrokerReadinessResponse,
  BrokerageStatusResponse,
  CreateBrokerPortalRequest,
} from "../types";

/**
 * Mirrors Rust's `should_use_signed_broker_api`: once a user is on Vault v2,
 * onboarding onto v2 (schema 0 with v2 enabled), or under mandatory v2 cutoff
 * (`vault_v2_required`), legacy portal links are disabled in favor of gated
 * in-app management.
 */
export function shouldUseInAppBrokerManagement(status?: BrokerageStatusResponse | null): boolean {
  if (!status) return false;
  return (
    status.vault_schema_version >= 2 ||
    status.vault_v2_required ||
    (status.vault_v2_enabled && status.vault_schema_version === 0)
  );
}

/**
 * Only show legacy web portal links when Cloud positively confirmed a
 * legacy-compatible vault (avoiding legacy fallbacks while loading or offline).
 */
export function shouldShowLegacyBrokerPortalLinks(
  status?: BrokerageStatusResponse | null,
): boolean {
  return !!status && !shouldUseInAppBrokerManagement(status);
}

export function isBrokerReadinessBlocking(readiness?: BrokerReadiness | null): boolean {
  if (!readiness) return false;
  return (
    readiness.state === "pending_deletion" ||
    readiness.state === "device_revoked" ||
    readiness.state === "root_epoch_mismatch" ||
    (readiness.state === "upgrade_available" && readiness.mandatory) ||
    (readiness.state === "recent_auth_required" && readiness.mandatory) ||
    (readiness.state === "trust_required" && readiness.mandatory)
  );
}

export function doesBrokerReadinessNeedAttention(
  response?: BrokerReadinessResponse | null,
): boolean {
  if (!response) return false;
  const { readiness, status } = response;
  if (status?.deletion_status && status.deletion_status !== "none") {
    return status.deletion_status !== "confirmed";
  }
  switch (readiness.state) {
    case "upgrade_available":
    case "recent_auth_required":
    case "pending_deletion":
    case "device_revoked":
    case "root_epoch_mismatch":
      return true;
    case "trust_required":
      return (
        readiness.vault_schema_version > 0 &&
        (readiness.mandatory || readiness.active_connection_count > 0)
      );
    default:
      return false;
  }
}

export function isBrokerMigrationPromptNeeded(response?: BrokerReadinessResponse | null): {
  needed: boolean;
  mandatory: boolean;
} {
  if (!response) return { needed: false, mandatory: false };
  const { readiness } = response;
  if (readiness.state === "upgrade_available") {
    return { needed: true, mandatory: readiness.mandatory };
  }
  if (readiness.state === "recent_auth_required" && readiness.reason === "vault_upgrade") {
    return { needed: true, mandatory: readiness.mandatory };
  }
  if (
    readiness.state === "trust_required" &&
    (readiness.mandatory || readiness.active_connection_count > 0) &&
    readiness.vault_schema_version === 1
  ) {
    return { needed: true, mandatory: readiness.mandatory };
  }
  return { needed: false, mandatory: false };
}

function isPendingDeletionStatus(data?: BrokerReadinessResponse): boolean {
  const statusDeletion = data?.status?.deletion_status;
  if (statusDeletion === "pending" || statusDeletion === "requested") {
    return true;
  }
  const readiness = data?.readiness;
  return (
    readiness?.state === "pending_deletion" &&
    (readiness.status === "pending" || readiness.status === "requested")
  );
}

export function useBrokerReadiness(options?: { enabled?: boolean; allowSilentUpgrade?: boolean }) {
  const allowSilentUpgrade = options?.allowSilentUpgrade ?? false;
  const queryClient = useQueryClient();
  const query = useQuery<BrokerReadinessResponse, Error>({
    queryKey: [QueryKeys.BROKER_READINESS, allowSilentUpgrade],
    queryFn: () => getBrokerReadiness({ allowSilentUpgrade }),
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
    retry: false,
    refetchInterval: (q) => (isPendingDeletionStatus(q.state.data) ? 5_000 : false),
  });

  const wasPendingDeletionRef = useRef(false);
  const isPendingDeletion = isPendingDeletionStatus(query.data);
  const deletionStatus = query.data?.status?.deletion_status;
  useEffect(() => {
    if (
      wasPendingDeletionRef.current &&
      !isPendingDeletion &&
      (deletionStatus === "confirmed" || deletionStatus === "none")
    ) {
      // Deletion finished: clear/refresh remote broker inventory (local accounts stay untouched).
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    }
    wasPendingDeletionRef.current = isPendingDeletion;
  }, [deletionStatus, isPendingDeletion, queryClient]);

  return query;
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

/**
 * Create a signed SnapTrade Connect/Reconnect portal URL, open it in the browser,
 * and refresh brokerage connections & accounts once when the user returns to the window.
 */
export function useCreateBrokerPortal() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const focusCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      focusCleanupRef.current?.();
      focusCleanupRef.current = null;
    };
  }, []);

  return useMutation({
    mutationFn: async (request?: CreateBrokerPortalRequest) => {
      const response = await createBrokerPortalUrl(request);
      await openUrlInBrowser(response.redirectUrl);
      return response;
    },
    onSuccess: () => {
      focusCleanupRef.current?.();
      if (typeof window !== "undefined") {
        const handleReturn = () => {
          focusCleanupRef.current?.();
          focusCleanupRef.current = null;
          void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
          void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
          void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
        };
        window.addEventListener("focus", handleReturn, { once: true });
        focusCleanupRef.current = () => window.removeEventListener("focus", handleReturn);
      }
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
