// useSyncActions
// React Query mutations for device sync operations.
// Each invalidates ['sync'] queries on success.
// Replaces: OPERATION_START/END, all useCallback wrappers for operations.
// ========================================================================

import { QueryKeys } from "@/lib/query-keys";
import type { DestructiveTrustResetRequest } from "@/features/wealthfolio-connect/types";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { syncService } from "../services/sync-service";
import { RESTORE_OPERATION_QUERY_KEY } from "./use-restore-operation";

export function useSyncActions() {
  const queryClient = useQueryClient();

  const invalidateSync = () => {
    queryClient.invalidateQueries({ queryKey: ["sync"] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
  };

  const invalidateSyncAndBroker = () => {
    invalidateSync();
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
  };

  const enableSync = useMutation({
    mutationFn: (options?: { portfolioSyncEnabled?: boolean }) => syncService.enableSync(options),
    onSuccess: invalidateSync,
  });

  const resetSync = useMutation({
    mutationFn: async () => {
      await syncService.resetSync();
    },
    onSuccess: invalidateSyncAndBroker,
  });

  const resetTrustRecoverable = useMutation({
    mutationFn: (reason?: string) => syncService.resetTrustRecoverable(reason),
    onSuccess: invalidateSyncAndBroker,
  });

  const resetTrustDestructive = useMutation({
    mutationFn: (request: DestructiveTrustResetRequest) =>
      syncService.resetTrustDestructive(request),
    onSuccess: invalidateSyncAndBroker,
  });

  const resetPortfolioSync = useMutation({
    mutationFn: () => syncService.resetPortfolioSync(),
    onSuccess: invalidateSync,
  });

  const reinitializeSync = useMutation({
    mutationFn: () => syncService.reinitializeSync(),
    onSuccess: invalidateSync,
  });

  const handleRecovery = useMutation({
    mutationFn: () => syncService.handleRecovery(),
    onSuccess: invalidateSync,
  });

  const clearSyncData = useMutation({
    mutationFn: () => syncService.clearSyncData(),
    onSuccess: invalidateSync,
  });

  const startBgSync = useMutation({
    mutationFn: () => syncService.startBackgroundEngine(),
    onSuccess: invalidateSync,
  });

  const stopBgSync = useMutation({
    mutationFn: () => syncService.stopBackgroundEngine(),
    onSuccess: invalidateSync,
  });

  const generateSnapshot = useMutation({
    mutationFn: () => syncService.generateSnapshotNow(),
    onSuccess: invalidateSync,
  });

  const triggerSyncCycle = useMutation({
    mutationFn: () => syncService.triggerSyncCycle(),
    onSuccess: invalidateSync,
  });

  const setPaused = useMutation({
    mutationFn: (paused: boolean) => syncService.setPaused(paused),
    onSuccess: invalidateSync,
  });

  const setPortfolioSyncEnabled = useMutation({
    mutationFn: (enabled: boolean) => syncService.setPortfolioSyncEnabled(enabled),
    onSuccess: (_data, enabled) => {
      if (!enabled) {
        queryClient.setQueryData(RESTORE_OPERATION_QUERY_KEY, null);
      }
      invalidateSync();
    },
  });

  const retryUnresolved = useMutation({
    mutationFn: () => syncService.retryUnresolved(),
    onSuccess: invalidateSync,
  });

  const dismissUnresolved = useMutation({
    mutationFn: () => syncService.dismissUnresolved(),
    onSuccess: invalidateSync,
  });

  return {
    enableSync,
    resetSync,
    resetTrustRecoverable,
    resetTrustDestructive,
    resetPortfolioSync,
    reinitializeSync,
    handleRecovery,
    clearSyncData,
    startBgSync,
    stopBgSync,
    generateSnapshot,
    triggerSyncCycle,
    setPaused,
    setPortfolioSyncEnabled,
    retryUnresolved,
    dismissUnresolved,
  };
}
