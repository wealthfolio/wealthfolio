import { useOptionalWealthfolioConnect } from "@/features/wealthfolio-connect";
import { isSubscriptionStatusActive } from "@/features/wealthfolio-connect/lib/plan-capabilities";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { syncService } from "../services/sync-service";
import { SyncStates } from "../types";
import {
  deriveDeviceSyncStatus,
  type DerivedDeviceSyncStatus,
  type DeriveDeviceSyncStatusInput,
  type DeviceSyncStatusReason,
  type DeviceSyncTier,
} from "../utils/device-sync-status";
import { useSyncStatus } from "./use-sync-status";

export {
  deriveDeviceSyncStatus,
  type DerivedDeviceSyncStatus,
  type DeriveDeviceSyncStatusInput,
  type DeviceSyncStatusReason,
  type DeviceSyncTier,
};

export function useBrowserOnlineStatus(): boolean {
  const [isOnline, setIsOnline] = useState<boolean>(() =>
    typeof navigator === "undefined" ? true : navigator.onLine,
  );

  useEffect(() => {
    if (typeof window === "undefined") return;
    const handleOnline = () => setIsOnline(true);
    const handleOffline = () => setIsOnline(false);
    window.addEventListener("online", handleOnline);
    window.addEventListener("offline", handleOffline);
    return () => {
      window.removeEventListener("online", handleOnline);
      window.removeEventListener("offline", handleOffline);
    };
  }, []);

  return isOnline;
}

/**
 * Local-only device sync status for global chrome (sidebar dot, mobile banner,
 * app-layout pause awareness). Reads only local SQLite engine telemetry via
 * `device_sync_engine_status` — NEVER triggers remote cloud HTTP polling.
 */
export function useLocalDeviceSyncStatus() {
  const { isConnected, isEnabled, userInfo } = useOptionalWealthfolioConnect();
  const hasSubscription = isSubscriptionStatusActive(userInfo?.team?.subscription_status);
  const enabled = !!isEnabled && !!isConnected && !!hasSubscription;
  const isOnline = useBrowserOnlineStatus();

  const engineQuery = useQuery({
    queryKey: ["sync", "engine", "local", enabled ? "enabled" : "disabled"],
    queryFn: async () => {
      try {
        return await syncService.getEngineStatus();
      } catch {
        return null;
      }
    },
    enabled,
    refetchInterval: 30_000,
    staleTime: 10_000,
  });

  const engineStatus = engineQuery.data ?? null;
  const hasLocalEngineActivity =
    engineStatus !== null &&
    (engineStatus.portfolioSyncEnabled === true ||
      engineStatus.backgroundRunning ||
      engineStatus.paused === true ||
      engineStatus.cursor > 0 ||
      engineStatus.lastCycleStatus !== null ||
      (engineStatus.waitingToSend ?? 0) > 0 ||
      (engineStatus.unresolvedOutgoing ?? 0) > 0);

  const derived = useMemo(
    () =>
      deriveDeviceSyncStatus({
        syncState: hasLocalEngineActivity ? SyncStates.READY : SyncStates.FRESH,
        device: hasLocalEngineActivity ? { trustState: "trusted" } : null,
        engineStatus: hasLocalEngineActivity ? engineStatus : null,
        isOnline,
      }),
    [hasLocalEngineActivity, engineStatus, isOnline],
  );

  return {
    ...derived,
    engineStatus,
    isLoading: enabled && engineQuery.isLoading,
    isOnline,
  };
}

export function useDeviceSyncStatus() {
  const raw = useSyncStatus();
  const isOnline = useBrowserOnlineStatus();

  const derived = useMemo(
    () =>
      deriveDeviceSyncStatus({
        syncState: raw.syncState,
        device: raw.device,
        engineStatus: raw.engineStatus,
        isOnline,
      }),
    [raw.syncState, raw.device, raw.engineStatus, isOnline],
  );

  return {
    ...raw,
    ...derived,
    isOnline,
  };
}
