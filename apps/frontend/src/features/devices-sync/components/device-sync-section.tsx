// DeviceSyncSection
// Main UI for device sync - shows appropriate UI based on sync state
// State Machine: FRESH → REGISTERED → READY (+ STALE, RECOVERY)
// ==================================================================

import { openUrlInBrowser } from "@/adapters";
import {
  getBrokerUiState,
  useBrokerReadiness,
} from "@/features/wealthfolio-connect/hooks/use-broker-readiness";
import type {
  BrokerageStatusResponse,
  DestructiveTrustResetRequest,
} from "@/features/wealthfolio-connect/types";
import { QueryKeys } from "@/lib/query-keys";
import { formatDistanceToNow } from "@/lib/utils";
import { DesktopIcon } from "@phosphor-icons/react/dist/csr/Desktop";
import { DeviceMobileIcon } from "@phosphor-icons/react/dist/csr/DeviceMobile";
import { DevicesIcon } from "@phosphor-icons/react/dist/csr/Devices";
import { GlobeIcon } from "@phosphor-icons/react/dist/csr/Globe";
import { HardDrivesIcon } from "@phosphor-icons/react/dist/csr/HardDrives";
import { useQueryClient } from "@tanstack/react-query";
import {
  Icons,
  isKeyboardEventComposing,
  Skeleton,
  Spinner,
  useLocalizationSettings,
} from "@wealthfolio/ui";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@wealthfolio/ui/components/ui/alert-dialog";
import { Avatar, AvatarFallback } from "@wealthfolio/ui/components/ui/avatar";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@wealthfolio/ui/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@wealthfolio/ui/components/ui/dropdown-menu";
import { Input } from "@wealthfolio/ui/components/ui/input";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@wealthfolio/ui/components/ui/tooltip";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import {
  deriveDeviceSyncStatus,
  type DerivedDeviceSyncStatus,
  useDevices,
  useRenameDevice,
  useRevokeDevice,
  useRestoreOperation,
  useSyncActions,
  useSyncStatus,
  type RestoreOperation,
} from "../hooks";
import {
  isRestoreFinished,
  restoreVisibilityOf,
  useRestoreVisibility,
} from "../hooks/use-restore-operation";
import { SyncStates, type Device } from "../types";
import { useOnlineStatus } from "../utils/device-sync-status";
import { logSyncError, userFacingSyncErrorMessage } from "../utils/error-messages";
import { E2EESetupCard } from "./e2ee-setup-card";
import { AddDeviceWizard, JoinDeviceWizard, WaitingState } from "./pairing-flow";
import { RecoveryDialog } from "./recovery-dialog";
import { RestoreOperationView } from "./restore-operation-view";
import { SyncReportDialog } from "./sync-report-dialog";
import { restoreWizardProgress, type DeviceSetupMode } from "./device-setup-steps";
import { DeviceSetupDialog, WizardLayout } from "./device-setup-wizard";

const PORTAL_DEVICES_URL = "https://connect.wealthfolio.app/settings/devices";

function engineNeedsBootstrap(engineStatus: ReturnType<typeof useSyncStatus>["engineStatus"]) {
  return (
    engineStatus?.lastCycleStatus === "wait_snapshot" ||
    engineStatus?.lastCycleStatus === "stale_cursor" ||
    engineStatus?.bootstrapRequired === true
  );
}

/** Whether the recovery dialog should show this operation right now. */
function wantsRestoreDialog(operation: RestoreOperation): boolean {
  const wanted = restoreVisibilityOf(operation.operationId);
  if (wanted === false || operation.phase === "cancelled") return false;
  // It opens by itself only when it needs the user's approval; otherwise only
  // for attempts the user started, asked to see or approved. The banner covers
  // the rest.
  return (
    operation.phase === "awaiting_consent" ||
    operation.phase === "awaiting_source_confirmation" ||
    wanted === true
  );
}

const platformIcons: Record<string, typeof DesktopIcon> = {
  macos: DesktopIcon,
  mac: DesktopIcon,
  windows: DesktopIcon,
  linux: DesktopIcon,
  ios: DeviceMobileIcon,
  android: DeviceMobileIcon,
  server: HardDrivesIcon,
  web: GlobeIcon,
};

export function DeviceSyncSection() {
  const { t } = useTranslation();
  const status = useSyncStatus();
  const actions = useSyncActions();
  const revokeDevice = useRevokeDevice();
  const queryClient = useQueryClient();
  const brokerReadinessQuery = useBrokerReadiness({ enabled: true });
  const brokerStatus = brokerReadinessQuery.data?.status ?? null;
  const brokerUi = getBrokerUiState(brokerReadinessQuery);
  const hasBrokerVaultV2 = (brokerStatus?.vault_schema_version ?? 0) >= 2;

  // Chosen when pairing opens and kept for the whole flow, even if the device's
  // trust changes underneath it (keys arrive while joining).
  const [pairingMode, setPairingMode] = useState<"add" | "join" | null>(null);
  const [isPairingAgain, setIsPairingAgain] = useState(false);
  const isPairingOpen = pairingMode !== null;
  const [showResetPortfolioDialog, setShowResetPortfolioDialog] = useState(false);
  const [showRecoverableTrustResetDialog, setShowRecoverableTrustResetDialog] = useState(false);
  const [showDestructiveTrustResetDialog, setShowDestructiveTrustResetDialog] = useState(false);
  const [isResettingTrustRecoverable, setIsResettingTrustRecoverable] = useState(false);
  const [isResettingTrustDestructive, setIsResettingTrustDestructive] = useState(false);
  const [portfolioResetPhase, setPortfolioResetPhase] = useState<
    "idle" | "resetting" | "uploading"
  >("idle");
  const [showRecoveryDialog, setShowRecoveryDialog] = useState(false);
  const [showReportDialog, setShowReportDialog] = useState(false);
  const [showTroubleshooting, setShowTroubleshooting] = useState(false);
  const [showRegisteredReset, setShowRegisteredReset] = useState(false);
  const [isRefreshing, setIsRefreshing] = useState(false);
  const [isUploadingSnapshot, setIsUploadingSnapshot] = useState(false);
  const [isCheckingClockSync, setIsCheckingClockSync] = useState(false);
  const isCheckingClockSyncRef = useRef(false);
  const isResettingPortfolioRef = useRef(false);

  const isPortfolioSyncEnabled = status.engineStatus?.portfolioSyncEnabled !== false;
  // The runtime owns restoration; this section only displays it outside pairing.
  const restore = useRestoreOperation({
    enabled: status.syncState === SyncStates.READY && isPortfolioSyncEnabled,
  });
  const restoreOperation = restore.operation;
  const restoreVisibility = useRestoreVisibility();
  const isOnline = useOnlineStatus();
  const hasUnfinishedRestore = !!restoreOperation && restoreOperation.phase !== "ready";
  const restoreNeedsAction =
    !!restoreOperation &&
    (restoreOperation.phase === "awaiting_consent" ||
      restoreOperation.phase === "awaiting_source_confirmation" ||
      restoreOperation.phase === "failed" ||
      restoreOperation.phase === "cancelled");
  const unfinishedRestoreState: "none" | "running" | "needs_action" = !hasUnfinishedRestore
    ? "none"
    : restoreNeedsAction
      ? "needs_action"
      : "running";

  const derivedStatus = deriveDeviceSyncStatus({
    syncState: status.syncState,
    device: status.device,
    engineStatus: status.engineStatus,
    isOnline,
    unfinishedRestore: unfinishedRestoreState,
  });
  const isBackgroundRunning = status.engineStatus?.backgroundRunning ?? false;
  const isSyncPaused = status.engineStatus?.paused ?? !isBackgroundRunning;
  const hasUnsentLocalChanges =
    derivedStatus.waitingToSend > 0 || derivedStatus.unresolvedOutgoing > 0;
  const isCurrentDeviceTrusted = status.device?.trustState === "trusted";

  const pairingModeForDevice: "add" | "join" =
    isCurrentDeviceTrusted && status.syncState === SyncStates.READY ? "add" : "join";
  const openPairingDialog = useCallback(() => {
    setPairingMode(pairingModeForDevice);
  }, [pairingModeForDevice]);

  const devicesRefreshTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    return () => {
      if (devicesRefreshTimerRef.current) {
        clearTimeout(devicesRefreshTimerRef.current);
      }
    };
  }, []);

  const handlePairingComplete = useCallback(() => {
    // The pairing window already showed this restore finishing; the recovery
    // dialog must not open with the same result as the window closes.
    if (restoreOperation) restoreVisibility.hide(restoreOperation.operationId);
    setPairingMode(null);
    queryClient.invalidateQueries({ queryKey: ["sync", "device", "current"] });
    queryClient.invalidateQueries({ queryKey: ["sync", "devices"] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
    queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    status.refetch();
    // On the issuer, the newly paired device may finish its `/confirm` call a
    // couple seconds after the issuer closes the wizard; schedule one bounded
    // follow-up refresh so its status flips from "Needs setup" to "Connected".
    if (devicesRefreshTimerRef.current) {
      clearTimeout(devicesRefreshTimerRef.current);
    }
    devicesRefreshTimerRef.current = setTimeout(() => {
      devicesRefreshTimerRef.current = null;
      queryClient.invalidateQueries({ queryKey: ["sync", "devices"] });
      queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_READINESS] });
    }, 4000);
  }, [queryClient, status.refetch, restoreOperation, restoreVisibility]);

  // Cloud never replaces a bound signing key, so the device has to leave and come back. This
  // leaves portfolio sync off: turning it on asks before replacing local data.
  const handlePairAgain = async () => {
    if (!status.device) return;
    setIsPairingAgain(true);
    try {
      await revokeDevice.mutateAsync(status.device.id);
      await actions.clearSyncData.mutateAsync();
      const result = await actions.enableSync.mutateAsync({ portfolioSyncEnabled: false });
      if (result.needsPairing) setPairingMode("join");
    } catch (err) {
      logSyncError("Pair again after losing the signing key failed", err);
      toast.error(userFacingSyncErrorMessage(err));
    } finally {
      setIsPairingAgain(false);
    }
  };

  const handleResetSyncOrPromptDestructive = useCallback(async () => {
    if (hasBrokerVaultV2 && actions.resetTrustDestructive) {
      setShowDestructiveTrustResetDialog(true);
      return;
    }
    await actions.resetSync.mutateAsync();
  }, [actions.resetSync, actions.resetTrustDestructive, hasBrokerVaultV2]);

  const handleConfirmDestructiveTrustReset = useCallback(async () => {
    if (!actions.resetTrustDestructive) return;
    const destructiveConfirmation = brokerStatus?.destructive_reset_confirmation ?? null;
    if (!destructiveConfirmation) {
      toast.error(t("sync:trustReset.recentAuthRequired"));
      return;
    }
    setIsResettingTrustDestructive(true);
    try {
      await actions.resetTrustDestructive.mutateAsync({
        expectedVaultId: destructiveConfirmation.expected_vault_id,
        expectedRootEpoch: destructiveConfirmation.expected_root_epoch,
        expectedVaultRevision: destructiveConfirmation.expected_vault_revision,
        reason: "all_devices_lost",
      });
      setShowDestructiveTrustResetDialog(false);
      toast.success(t("sync:trustReset.destructiveSuccessTitle"), {
        description: t("sync:trustReset.destructiveSuccessDescription"),
      });
    } catch (err) {
      logSyncError("Destructive trust reset failed", err);
      toast.error(t("sync:trustReset.destructiveFailedTitle"), {
        description: userFacingSyncErrorMessage(err),
      });
    } finally {
      setIsResettingTrustDestructive(false);
    }
  }, [actions.resetTrustDestructive, brokerStatus?.destructive_reset_confirmation, t]);

  const handlePairingCancel = useCallback(() => {
    // Leaving the pairing window keeps a running restore in the background.
    if (restoreOperation) restoreVisibility.hide(restoreOperation.operationId);
    setPairingMode(null);
    queryClient.invalidateQueries({ queryKey: ["sync", "devices"] });
  }, [queryClient, restoreOperation, restoreVisibility]);

  const handleRefresh = useCallback(() => {
    queryClient.invalidateQueries({ queryKey: ["sync", "device", "current"] });
    status.refetch();
  }, [queryClient, status.refetch]);

  const handleRefreshDevices = useCallback(() => {
    setIsRefreshing(true);
    queryClient.invalidateQueries({ queryKey: ["sync", "devices"] });
    setTimeout(() => setIsRefreshing(false), 600);
  }, [queryClient]);

  const handleToggleEngine = useCallback(async () => {
    try {
      const nextPaused = !isSyncPaused;
      if (actions.setPaused) {
        await actions.setPaused.mutateAsync(nextPaused);
      } else if (nextPaused) {
        await actions.stopBgSync.mutateAsync();
      } else {
        await actions.startBgSync.mutateAsync();
      }
      toast.success(
        t(nextPaused ? "sync:engine.backgroundPaused" : "sync:engine.backgroundResumed"),
      );
    } catch (err) {
      logSyncError("Failed to update background sync", err);
      toast.error(t("sync:engine.updateFailed"), {
        description: userFacingSyncErrorMessage(err),
      });
    }
  }, [actions, isSyncPaused, t]);

  const handleRetryUnresolved = useCallback(async () => {
    if (!actions.retryUnresolved) return;
    try {
      const result = await actions.retryUnresolved.mutateAsync();
      if ((result?.outgoingRetried ?? 0) > 0) {
        toast.success(t("sync:unresolved.retryingToast"));
      } else {
        toast.message(t("sync:unresolved.nothingToRetryToast"));
      }
    } catch (err) {
      logSyncError("Failed to retry unresolved sync items", err);
      toast.error(t("sync:unresolved.retryFailed"), {
        description: userFacingSyncErrorMessage(err),
      });
    }
  }, [actions, t]);

  const handleDismissUnresolved = useCallback(async () => {
    if (!actions.dismissUnresolved) return;
    try {
      await actions.dismissUnresolved.mutateAsync();
      toast.success(t("sync:unresolved.dismissedToast"));
    } catch (err) {
      logSyncError("Failed to dismiss unresolved sync items", err);
      toast.error(t("sync:unresolved.dismissFailed"), {
        description: userFacingSyncErrorMessage(err),
      });
    }
  }, [actions, t]);

  const startRestore = restore.start.mutateAsync;
  const startRecovery = useCallback(
    (newAttempt: boolean) => {
      startRestore({ newAttempt })
        .then((operation) => {
          if (operation && newAttempt) restoreVisibility.show(operation.operationId);
        })
        .catch((err) => {
          logSyncError("Restore check failed", err);
          if (newAttempt) {
            toast.error(t("sync:bootstrap.couldNotRetryTitle"), {
              description: userFacingSyncErrorMessage(err),
            });
          }
        });
    },
    [startRestore, restoreVisibility, t],
  );

  const handleUploadSnapshotNow = useCallback(async () => {
    setIsUploadingSnapshot(true);
    try {
      const result = await actions.generateSnapshot.mutateAsync();
      if (result.status === "uploaded") {
        toast.success(t("sync:snapshot.uploadedTitle"), {
          description: t("sync:snapshot.uploadedDescription"),
        });
        return;
      }
      if (result.status === "skipped") {
        toast.message(t("sync:snapshot.skippedTitle"), {
          description: result.message,
        });
        return;
      }
      if (result.status === "cancelled") {
        toast.message(t("sync:snapshot.cancelledTitle"), {
          description: result.message,
        });
        return;
      }
      toast.message(t("sync:snapshot.resultTitle"), {
        description: result.message,
      });
    } catch (err) {
      logSyncError("Snapshot upload failed", err);
      toast.error(t("sync:snapshot.failedTitle"), {
        description: userFacingSyncErrorMessage(err),
      });
    } finally {
      setIsUploadingSnapshot(false);
    }
  }, [actions, t]);

  const handleCheckClockSync = useCallback(async () => {
    if (isCheckingClockSyncRef.current) return;
    isCheckingClockSyncRef.current = true;
    setIsCheckingClockSync(true);
    try {
      await actions.triggerSyncCycle.mutateAsync();
    } catch (err) {
      logSyncError("Manual clock-skew sync retry failed", err);
      toast.error(t("sync:bootstrap.couldNotRetryTitle"), {
        description: userFacingSyncErrorMessage(err),
      });
    } finally {
      isCheckingClockSyncRef.current = false;
      setIsCheckingClockSync(false);
    }
  }, [actions.triggerSyncCycle, t]);

  const handleResetPortfolioConfirm = useCallback(async () => {
    if (isResettingPortfolioRef.current) return;
    isResettingPortfolioRef.current = true;
    setPortfolioResetPhase("resetting");
    try {
      await actions.resetPortfolioSync.mutateAsync();
    } catch (err) {
      logSyncError("Portfolio sync stream reset failed", err);
      toast.error(t("sync:resetPortfolio.resetFailed"), {
        description: userFacingSyncErrorMessage(err),
      });
      isResettingPortfolioRef.current = false;
      setPortfolioResetPhase("idle");
      return;
    }

    setPortfolioResetPhase("uploading");
    try {
      const uploadResult = await actions.generateSnapshot.mutateAsync();
      setShowResetPortfolioDialog(false);
      if (uploadResult.status === "uploaded") {
        toast.success(t("sync:resetPortfolio.successTitle"), {
          description: t("sync:resetPortfolio.successDescription"),
        });
      } else {
        setShowTroubleshooting(true);
        toast.warning(t("sync:resetPortfolio.uploadRetryTitle"), {
          description: t("sync:resetPortfolio.uploadRetryDescription"),
        });
      }
    } catch (err) {
      logSyncError("Post-reset snapshot upload failed", err);
      setShowResetPortfolioDialog(false);
      setShowTroubleshooting(true);
      toast.warning(t("sync:resetPortfolio.uploadRetryTitle"), {
        description: t("sync:resetPortfolio.uploadRetryDescription"),
      });
    } finally {
      isResettingPortfolioRef.current = false;
      setPortfolioResetPhase("idle");
    }
  }, [actions.generateSnapshot, actions.resetPortfolioSync, t]);

  const handleRecoverableTrustResetConfirm = useCallback(async () => {
    if (!actions.resetTrustRecoverable || isResettingTrustRecoverable) return;
    setIsResettingTrustRecoverable(true);
    try {
      await actions.resetTrustRecoverable.mutateAsync("user_request");
      setShowRecoverableTrustResetDialog(false);
      toast.success(t("sync:trustReset.recoverableSuccessTitle"), {
        description: t("sync:trustReset.recoverableSuccessDescription"),
      });
    } catch (err) {
      logSyncError("Recoverable trust reset failed", err);
      toast.error(t("sync:trustReset.recoverableFailedTitle"), {
        description: userFacingSyncErrorMessage(err),
      });
    } finally {
      setIsResettingTrustRecoverable(false);
    }
  }, [actions.resetTrustRecoverable, isResettingTrustRecoverable, t]);

  // Keep recovery dialog strictly in sync with RECOVERY state.
  useEffect(() => {
    setShowRecoveryDialog(status.syncState === SyncStates.RECOVERY);
  }, [status.syncState]);

  // Recurring check. The runtime reports the operation that already owns
  // restoration (active, failed or cancelled) instead of starting another.
  const needsBootstrap = engineNeedsBootstrap(status.engineStatus);
  const restoreStartPending = restore.start.isPending;
  // A Ready restore still answers the check until the committed state requires
  // another; asking again would only get it back, every couple of seconds.
  const restoreSettled =
    restoreOperation?.phase === "ready" && !status.engineStatus?.bootstrapRequired;
  useEffect(() => {
    if (status.syncState !== SyncStates.READY || !isCurrentDeviceTrusted || !isPortfolioSyncEnabled)
      return;
    if (isPairingOpen || status.engineIsFetching || !needsBootstrap) return;
    if (hasUnfinishedRestore || restoreSettled || restoreStartPending) return;

    const timer = window.setTimeout(() => startRecovery(false), 2000);
    return () => {
      window.clearTimeout(timer);
    };
  }, [
    status.syncState,
    status.engineIsFetching,
    isCurrentDeviceTrusted,
    isPortfolioSyncEnabled,
    isPairingOpen,
    needsBootstrap,
    hasUnfinishedRestore,
    restoreSettled,
    restoreStartPending,
    startRecovery,
  ]);

  const showRestoreDialog =
    isPortfolioSyncEnabled &&
    !!restoreOperation &&
    !isPairingOpen &&
    wantsRestoreDialog(restoreOperation);
  // Outside the dialog, an unfinished attempt stays reachable without popping up again.
  const showRestoreBanner =
    isPortfolioSyncEnabled &&
    !!restoreOperation &&
    !isPairingOpen &&
    !showRestoreDialog &&
    restoreOperation.phase !== "ready";

  // The one setup dialog. An open pairing always owns it, so an automatic
  // restore never stacks a second dialog or asks for approval twice.
  const setupMode: DeviceSetupMode | null = pairingMode ?? (showRestoreDialog ? "recover" : null);
  const canPair =
    status.syncState === SyncStates.READY ||
    status.syncState === SyncStates.REGISTERED ||
    status.syncState === SyncStates.STALE;
  const setupTitle =
    setupMode === "recover"
      ? t("sync:restore.dialogTitle")
      : setupMode === "add"
        ? t("sync:pairing.connectAnotherTitle")
        : status.syncState === SyncStates.STALE
          ? t("sync:stale.updateThisDevice")
          : t("sync:pairing.connectThisDeviceTitle");
  const handleSetPortfolioSyncEnabled = useCallback(
    async (enabled: boolean) => {
      try {
        const updatedStatus = await actions.setPortfolioSyncEnabled.mutateAsync(enabled);
        if (enabled && updatedStatus?.bootstrapRequired) {
          startRecovery(true);
          return;
        }
        toast.success(
          enabled
            ? t("sync:engine.portfolioSyncTurnedOn")
            : t("sync:engine.portfolioSyncTurnedOff"),
        );
      } catch (err) {
        logSyncError("Device sync preference update failed", err);
        toast.error(userFacingSyncErrorMessage(err, t("sync:engine.updateFailed")));
      }
    },
    [actions.setPortfolioSyncEnabled, startRecovery, t],
  );

  const handleEnableDeviceSyncAfterPairing = useCallback(() => {
    handlePairingComplete();
    void handleSetPortfolioSyncEnabled(true);
  }, [handlePairingComplete, handleSetPortfolioSyncEnabled]);

  const handleCancelInitialRestore = useCallback(() => {
    if (restoreOperation) {
      restoreVisibility.hide(restoreOperation.operationId);
    }
    // Only revert portfolio sync back to off when this attempt was started for
    // first-time setup. Stale-cursor recovery and unknown/missing status preserve
    // the user's prior sync choice and checkpoint.
    if (restoreOperation?.reason === "first_setup") {
      void actions.setPortfolioSyncEnabled.mutateAsync(false).catch(() => {});
    }
  }, [actions.setPortfolioSyncEnabled, restoreOperation, restoreVisibility]);

  const hideRestore = () => {
    if (restoreOperation) restoreVisibility.hide(restoreOperation.operationId);
  };
  const setupDialog = (
    <DeviceSetupDialog
      open={setupMode !== null}
      onOpenChange={(open) => {
        if (open) return;
        if (isPairingOpen) handlePairingCancel();
        else hideRestore();
      }}
      title={setupTitle}
    >
      {pairingMode && !canPair ? (
        <WizardLayout mode={pairingMode} progress={{ step: "connect" }}>
          <WaitingState
            title={t("sync:pairing.gettingReadyTitle")}
            description={t("sync:pairing.gettingReadyDescription")}
            onCancel={handlePairingCancel}
          />
        </WizardLayout>
      ) : pairingMode === "add" ? (
        <AddDeviceWizard onComplete={handlePairingComplete} onCancel={handlePairingCancel} />
      ) : pairingMode === "join" ? (
        <JoinDeviceWizard
          onComplete={handlePairingComplete}
          onCancel={handlePairingCancel}
          title={status.syncState === SyncStates.STALE ? setupTitle : undefined}
          primaryCompletionLabel={t("sync:result.setUpDeviceSync")}
          onPrimaryCompletion={handleEnableDeviceSyncAfterPairing}
        />
      ) : restoreOperation ? (
        <WizardLayout
          mode="recover"
          progress={restoreWizardProgress(restoreOperation)}
          onHide={isRestoreFinished(restoreOperation) ? undefined : hideRestore}
        >
          <RestoreOperationView
            operation={restoreOperation}
            controller={restore}
            onClose={hideRestore}
            onCancelled={handleCancelInitialRestore}
            waitingToSend={derivedStatus.waitingToSend + derivedStatus.unresolvedOutgoing}
          />
        </WizardLayout>
      ) : null}
    </DeviceSetupDialog>
  );

  const card = (() => {
    // Loading state (detecting)
    if (status.isLoading) {
      return (
        <Card>
          <CardHeader>
            <Skeleton className="h-5 w-32" />
            <Skeleton className="mt-2 h-4 w-64" />
          </CardHeader>
          <CardContent>
            <Skeleton className="h-20 w-full" />
          </CardContent>
        </Card>
      );
    }

    // Error during state detection
    if (status.error && status.syncState === SyncStates.FRESH) {
      return (
        <Card>
          <CardHeader>
            <CardTitle className="text-base font-medium">{t("sync:section.deviceSync")}</CardTitle>
            <CardDescription>{t("sync:errorState.failedToInitialize")}</CardDescription>
          </CardHeader>
          <CardContent>
            <div className="flex flex-col items-center justify-center py-6 text-center">
              <Icons.AlertCircle className="text-destructive mb-3 h-10 w-10 opacity-70" />
              <p className="text-destructive text-sm font-medium">
                {t("sync:errorState.initializationFailed")}
              </p>
              <p className="text-muted-foreground mt-1 max-w-sm text-xs">
                {userFacingSyncErrorMessage(status.error)}
              </p>
              <div className="mt-4 flex flex-wrap justify-center gap-2">
                <Button variant="outline" onClick={handleRefresh}>
                  <Icons.RefreshCw className="me-2 h-4 w-4" />
                  {t("common:retry")}
                </Button>
                <Button variant="ghost" onClick={() => setShowReportDialog(true)}>
                  {t("sync:report.action")}
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      );
    }

    // The device looks connected, but Cloud refuses its requests without the signing key.
    const isSigningKeyMissing =
      status.syncState === SyncStates.READY && brokerUi.message === "signing_key_missing";

    // Stays up while pairing again passes through the FRESH state.
    if (isPairingAgain || (isSigningKeyMissing && brokerUi.connectAction === "pair_again")) {
      return (
        <Card>
          <CardContent className="p-4">
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
            </div>
            <PairAgainPrompt
              onPairAgain={() => void handlePairAgain()}
              isPending={isPairingAgain}
            />
          </CardContent>
        </Card>
      );
    }

    // FRESH state - Show enable sync card
    if (status.syncState === SyncStates.FRESH) {
      return (
        <E2EESetupCard
          onPairingNeeded={openPairingDialog}
          knownTrustedDeviceCount={brokerStatus?.trusted_device_count ?? 0}
        />
      );
    }

    // ORPHANED state - Keys exist on server but no trusted devices to pair with. Losing the
    // signing key of the only trusted device ends up in the same place.
    if (
      status.syncState === SyncStates.ORPHANED ||
      (isSigningKeyMissing && brokerUi.connectAction === "reset")
    ) {
      return (
        <Card>
          <CardContent className="p-4">
            {/* Header row - matches other cards pattern */}
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
            </div>
            <OrphanedKeysPrompt
              brokerStatus={brokerStatus}
              onReinitialize={async () => {
                await actions.reinitializeSync.mutateAsync();
              }}
              onDestructiveReset={
                actions.resetTrustDestructive
                  ? async (request) => {
                      await actions.resetTrustDestructive.mutateAsync(request);
                    }
                  : undefined
              }
            />
          </CardContent>
        </Card>
      );
    }

    // REGISTERED state - Needs pairing with existing trusted device
    if (status.syncState === SyncStates.REGISTERED) {
      const destructiveConfirmation = brokerStatus?.destructive_reset_confirmation ?? null;
      const hasOtherTrustedDevices =
        status.trustedDevices.length > 0 || (brokerStatus?.trusted_device_count ?? 0) > 0;
      const resetPanelContent = (
        <>
          <p className="text-muted-foreground text-xs leading-relaxed">
            {hasOtherTrustedDevices
              ? t("sync:trustReset.registeredFallbackDescription")
              : t("sync:trustReset.destructiveDescription")}
          </p>
          {!destructiveConfirmation && (
            <p className="text-warning mt-1.5 text-xs">{t("sync:trustReset.recentAuthRequired")}</p>
          )}
          <Button
            className="mt-2.5"
            variant="outline"
            size="sm"
            onClick={() => setShowDestructiveTrustResetDialog(true)}
            disabled={isResettingTrustDestructive || !destructiveConfirmation}
          >
            <Icons.RefreshCw className="me-2 h-3.5 w-3.5" />
            {t("sync:trustReset.destructiveButton")}
          </Button>
        </>
      );

      return (
        <Card>
          <CardContent className="p-4">
            {/* Header row - matches other cards pattern */}
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
            </div>

            <div className="mt-4">
              <ConnectedDevicesList
                onResetSync={handleResetSyncOrPromptDestructive}
                onLinkDevice={openPairingDialog}
                mode="unpaired"
                trustedDeviceCount={status.trustedDevices.length}
              />
              {hasBrokerVaultV2 && actions.resetTrustDestructive && (
                <div className="mt-4 border-t pt-3" data-testid="registered-destructive-reset">
                  {hasOtherTrustedDevices ? (
                    <>
                      <button
                        type="button"
                        onClick={() => setShowRegisteredReset((open) => !open)}
                        aria-expanded={showRegisteredReset}
                        className="text-muted-foreground hover:text-foreground flex w-full items-center justify-between text-start text-xs font-medium"
                      >
                        <span>{t("sync:trustReset.registeredDisclosureHeading")}</span>
                        <Icons.ChevronDown
                          className={`h-4 w-4 transition-transform ${showRegisteredReset ? "rotate-180" : ""}`}
                          aria-hidden="true"
                        />
                      </button>
                      {showRegisteredReset && (
                        <div className="mt-3 rounded-lg border p-3">{resetPanelContent}</div>
                      )}
                    </>
                  ) : (
                    resetPanelContent
                  )}
                </div>
              )}
            </div>
          </CardContent>
        </Card>
      );
    }

    // STALE state - Keys are out of date, needs re-pairing
    if (status.syncState === SyncStates.STALE) {
      return (
        <Card>
          <CardContent className="p-4">
            {/* Header row - matches other cards pattern */}
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
            </div>

            <div className="flex flex-col items-center justify-center py-4 text-center sm:py-6">
              <div className="bg-warning-subtle mb-3 rounded-full p-2.5 sm:mb-4 sm:p-3">
                <Icons.RefreshCw className="text-warning h-5 w-5 sm:h-6 sm:w-6" />
              </div>
              <p className="text-foreground text-sm font-medium">
                {t("sync:stale.keysNeedUpdating")}
              </p>
              <p className="text-muted-foreground mt-1 max-w-xs text-xs">
                {t("sync:stale.keysNeedUpdatingDescription")}
              </p>
              <div className="mt-3 flex flex-wrap justify-center gap-2 sm:mt-4">
                <Button onClick={openPairingDialog}>
                  <Icons.Link className="me-2 h-4 w-4" />
                  {t("sync:stale.updateThisDevice")}
                </Button>
                {hasBrokerVaultV2 && actions.resetTrustDestructive && (
                  <Button
                    variant="outline"
                    onClick={() => setShowDestructiveTrustResetDialog(true)}
                    disabled={
                      isResettingTrustDestructive || !brokerStatus?.destructive_reset_confirmation
                    }
                  >
                    <Icons.RefreshCw className="me-2 h-4 w-4" />
                    {t("sync:trustReset.destructiveButton")}
                  </Button>
                )}
                <Button variant="ghost" onClick={() => setShowReportDialog(true)}>
                  {t("sync:report.action")}
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      );
    }

    // RECOVERY state - Device was removed or revoked on the server
    if (status.syncState === SyncStates.RECOVERY) {
      const isRecovering = actions.handleRecovery?.isPending ?? false;
      return (
        <Card data-testid="device-sync-recovery-card">
          <CardContent className="p-4">
            <div className="flex items-center gap-2">
              <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
              </div>
              <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
            </div>

            <div className="flex flex-col items-center justify-center py-4 text-center sm:py-6">
              <div className="bg-warning-subtle mb-3 rounded-full p-2.5 sm:mb-4 sm:p-3">
                <Icons.AlertTriangle className="text-warning h-5 w-5 sm:h-6 sm:w-6" />
              </div>
              <p className="text-foreground text-sm font-medium">{t("sync:recovery.title")}</p>
              <p className="text-muted-foreground mt-1 max-w-xs text-xs">
                {t("sync:recovery.description")}
              </p>
              <div className="mt-3 flex flex-wrap justify-center gap-2 sm:mt-4">
                <Button
                  onClick={() => void actions.handleRecovery?.mutateAsync()}
                  disabled={isRecovering}
                >
                  {isRecovering ? (
                    <>
                      <Spinner className="me-2 h-4 w-4" />
                      {t("sync:recovery.settingUp")}
                    </>
                  ) : (
                    t("sync:recovery.setUpAgain")
                  )}
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      );
    }

    // READY state - Show connected devices
    const isTrusted = isCurrentDeviceTrusted;
    // Show banner only when the engine actually reports it's stuck.
    // Don't use bootstrapRequired alone — it's derived from last_bootstrap_at
    // which can be NULL for devices bootstrapped before that column was added.
    const isWaitingForRemoteSnapshot =
      status.engineStatus?.lastCycleStatus === "wait_snapshot" ||
      status.engineStatus?.lastCycleStatus === "stale_cursor";
    const isTogglingEngine =
      actions.setPaused?.isPending || actions.startBgSync.isPending || actions.stopBgSync.isPending;
    const isRetryingUnresolved = actions.retryUnresolved?.isPending ?? false;
    const isDismissingUnresolved = actions.dismissUnresolved?.isPending ?? false;
    const isUpdatingPortfolioConsent = actions.setPortfolioSyncEnabled?.isPending ?? false;
    const localCursor = status.engineStatus?.cursor ?? 0;

    return (
      <>
        <Card>
          <CardContent className="p-4">
            {/* Header row - matches Broker connections / Accounts pattern */}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
                  <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
                </div>
                <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
                <SyncStatusDot
                  derived={derivedStatus}
                  hasEngineStatus={status.engineStatus !== null}
                />
              </div>
              <div className="flex flex-wrap items-center gap-1 sm:flex-nowrap">
                {isPortfolioSyncEnabled && !hasUnfinishedRestore && (
                  <>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="text-muted-foreground hover:text-foreground order-1 size-11 sm:hidden"
                      aria-label={t(
                        !isSyncPaused ? "sync:engine.pauseSync" : "sync:engine.resumeSync",
                      )}
                      onClick={handleToggleEngine}
                      disabled={isTogglingEngine}
                    >
                      {isTogglingEngine ? (
                        <Spinner className="h-4 w-4" />
                      ) : !isSyncPaused ? (
                        <Icons.PauseCircle className="h-4 w-4" />
                      ) : (
                        <Icons.PlayCircle className="h-4 w-4" />
                      )}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground hover:text-foreground order-1 hidden sm:inline-flex"
                      onClick={handleToggleEngine}
                      disabled={isTogglingEngine}
                    >
                      {isTogglingEngine ? (
                        <>
                          <Spinner className="h-4 w-4" />
                          {t("sync:engine.updating")}
                        </>
                      ) : !isSyncPaused ? (
                        <>
                          <Icons.PauseCircle className="h-4 w-4" />
                          {t("sync:engine.pauseSync")}
                        </>
                      ) : (
                        <>
                          <Icons.PlayCircle className="h-4 w-4" />
                          {t("sync:engine.resumeSync")}
                        </>
                      )}
                    </Button>
                  </>
                )}
                <Button
                  variant="ghost"
                  size="icon"
                  className="text-muted-foreground hover:text-foreground order-2 size-11 sm:size-8"
                  aria-label={t("common:refresh")}
                  onClick={handleRefreshDevices}
                  disabled={isRefreshing}
                >
                  <Icons.RefreshCw className={`h-4 w-4 ${isRefreshing ? "animate-spin" : ""}`} />
                </Button>
                {isTrusted && (
                  <div className="order-4 basis-full pt-1 sm:order-3 sm:basis-auto sm:pt-0">
                    <Button variant="outline" size="sm" onClick={openPairingDialog}>
                      <Icons.Plus className="me-1.5 h-3.5 w-3.5" />
                      {t("sync:connect.connectAnotherDevice")}
                    </Button>
                  </div>
                )}
                <DropdownMenu>
                  <DropdownMenuTrigger
                    render={
                      <Button
                        variant="ghost"
                        size="icon"
                        className="text-muted-foreground hover:text-foreground order-3 size-11 sm:order-4 sm:size-8"
                        data-testid="trusted-devices-options-trigger"
                      />
                    }
                  >
                    <Icons.MoreVertical className="h-4 w-4" />
                    <span className="sr-only">{t("sync:section.options")}</span>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem onClick={() => void openUrlInBrowser(PORTAL_DEVICES_URL)}>
                      <Icons.ExternalLink className="me-2 h-4 w-4" />
                      {t("sync:section.manageDevices")}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            </div>

            {/* Content */}
            <div className="mt-4">
              {isTrusted && !isPortfolioSyncEnabled && (
                <div
                  data-testid="sync-portfolio-off-banner"
                  className="bg-muted/40 mb-3 rounded-lg border px-3 py-3 text-xs"
                >
                  <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                    <div className="flex items-start gap-2.5">
                      <Icons.ShieldCheck className="text-foreground mt-0.5 h-4 w-4 shrink-0" />
                      <div className="min-w-0">
                        <p className="text-foreground font-medium">
                          {t("sync:status.portfolioSyncOff")}
                        </p>
                        <p className="text-muted-foreground mt-0.5 leading-relaxed">
                          {t("sync:quietStatus.portfolioSyncOffDescription")}
                        </p>
                      </div>
                    </div>
                    <Button
                      variant="outline"
                      size="sm"
                      className="text-foreground shrink-0 self-start sm:self-center"
                      onClick={() => void handleSetPortfolioSyncEnabled(true)}
                      disabled={isUpdatingPortfolioConsent}
                    >
                      {isUpdatingPortfolioConsent ? (
                        <>
                          <Spinner className="me-2 h-3.5 w-3.5" />
                          {t("sync:engine.updating")}
                        </>
                      ) : (
                        t("sync:engine.turnOnPortfolioSync")
                      )}
                    </Button>
                  </div>
                </div>
              )}
              {derivedStatus.reason === "update_needed" && (
                <div
                  data-testid="sync-update-required-banner"
                  className="bg-warning-subtle/50 border-warning/30 text-muted-foreground mb-3 rounded-md border px-3 py-3 text-xs"
                >
                  <div className="flex items-start gap-2">
                    <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <p className="text-foreground font-medium">
                        {t("sync:quietStatus.updateNeeded")}
                      </p>
                      <p className="mt-1 leading-relaxed">
                        {t("sync:quietStatus.updateNeededDescription")}
                      </p>
                    </div>
                  </div>
                </div>
              )}
              {derivedStatus.reason === "clock_skew" && (
                <div
                  data-testid="sync-clock-skew-banner"
                  className="bg-warning-subtle/50 border-warning/30 text-muted-foreground mb-3 rounded-md border px-3 py-3 text-xs"
                >
                  <div className="flex items-start gap-2">
                    <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <p className="text-foreground font-medium">
                        {t("sync:quietStatus.clockSkew")}
                      </p>
                      <p className="mt-1 leading-relaxed">
                        {t("sync:quietStatus.clockSkewDescription")}
                      </p>
                      <div className="mt-2 flex flex-wrap gap-2">
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => void handleCheckClockSync()}
                          disabled={isCheckingClockSync}
                        >
                          {isCheckingClockSync ? (
                            <>
                              <Spinner className="me-2 h-3.5 w-3.5" />
                              {t("sync:waitingSnapshot.checking")}
                            </>
                          ) : (
                            <>
                              <Icons.RefreshCw className="me-2 h-3.5 w-3.5" />
                              {t("sync:waitingSnapshot.checkAgain")}
                            </>
                          )}
                        </Button>
                        <Button variant="ghost" size="sm" onClick={() => setShowReportDialog(true)}>
                          {t("sync:report.action")}
                        </Button>
                      </div>
                    </div>
                  </div>
                </div>
              )}
              {derivedStatus.unresolvedCount > 0 && (
                <div
                  data-testid="sync-unresolved-banner"
                  className="bg-warning-subtle/50 border-warning/30 text-muted-foreground mb-3 rounded-md border px-3 py-3 text-xs"
                >
                  <div className="flex items-start gap-2">
                    <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <p className="text-foreground font-medium">
                        {t("sync:quietStatus.unresolvedChanges")}
                      </p>
                      <p className="mt-1 leading-relaxed">
                        {t("sync:quietStatus.unresolvedChangesDescription", {
                          count: derivedStatus.unresolvedCount,
                        })}
                      </p>
                      <div className="mt-2 flex flex-wrap gap-2">
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => void handleRetryUnresolved()}
                          disabled={isRetryingUnresolved || isDismissingUnresolved}
                        >
                          {isRetryingUnresolved ? (
                            <>
                              <Spinner className="me-2 h-3.5 w-3.5" />
                              {t("sync:unresolved.retrying")}
                            </>
                          ) : (
                            <>
                              <Icons.RefreshCw className="me-2 h-3.5 w-3.5" />
                              {t("sync:result.tryAgain")}
                            </>
                          )}
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => void handleDismissUnresolved()}
                          disabled={isRetryingUnresolved || isDismissingUnresolved}
                        >
                          {isDismissingUnresolved ? (
                            <>
                              <Spinner className="me-2 h-3.5 w-3.5" />
                              {t("sync:unresolved.dismissing")}
                            </>
                          ) : (
                            t("sync:unresolved.dismiss")
                          )}
                        </Button>
                        <Button variant="ghost" size="sm" onClick={() => setShowReportDialog(true)}>
                          {t("sync:report.action")}
                        </Button>
                      </div>
                    </div>
                  </div>
                </div>
              )}
              {derivedStatus.reason === "error" && (
                <div
                  data-testid="sync-error-banner"
                  className="bg-destructive-subtle border-destructive-subtle-border text-destructive-subtle-foreground mb-3 rounded-md border px-3 py-3 text-xs"
                >
                  <div className="flex items-start gap-2">
                    <Icons.AlertCircle className="text-destructive-subtle-foreground mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <p className="font-medium">{t("sync:status.syncError")}</p>
                      <p className="mt-1 leading-relaxed">
                        {t("sync:quietStatus.errorDescription")}
                      </p>
                      <div className="mt-2">
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => setShowReportDialog(true)}
                        >
                          {t("sync:report.action")}
                        </Button>
                      </div>
                    </div>
                  </div>
                </div>
              )}
              {showRestoreBanner && restoreOperation && (
                <RestoreBanner
                  operation={restoreOperation}
                  isStarting={restore.start.isPending}
                  onShow={() => restoreVisibility.show(restoreOperation.operationId)}
                  onFinishSetup={() => startRecovery(true)}
                />
              )}
              {isPortfolioSyncEnabled && isWaitingForRemoteSnapshot && !hasUnfinishedRestore && (
                <div className="bg-muted/60 text-muted-foreground mb-3 rounded-md px-3 py-3 text-xs">
                  <div className="flex items-start gap-2">
                    <Icons.Cloud className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <p className="text-foreground font-medium">
                        {isTrusted
                          ? t("sync:waitingSnapshot.otherDeviceFinishing")
                          : t("sync:waitingSnapshot.setupAlmostDone")}
                      </p>
                      <p className="mt-1 leading-relaxed">
                        {isTrusted
                          ? t("sync:waitingSnapshot.trustedHint")
                          : t("sync:waitingSnapshot.untrustedHint")}
                      </p>
                      <div className="mt-2 flex flex-wrap gap-2">
                        <Button
                          variant="outline"
                          size="sm"
                          onClick={() => startRecovery(true)}
                          disabled={restore.start.isPending}
                        >
                          {restore.start.isPending ? (
                            <>
                              <Spinner className="me-2 h-3.5 w-3.5" />
                              {t("sync:waitingSnapshot.checking")}
                            </>
                          ) : (
                            <>
                              <Icons.RefreshCw className="me-2 h-3.5 w-3.5" />
                              {t("sync:waitingSnapshot.checkAgain")}
                            </>
                          )}
                        </Button>
                        {isTrusted && (
                          <Button
                            variant="secondary"
                            size="sm"
                            onClick={handleUploadSnapshotNow}
                            disabled={isUploadingSnapshot}
                          >
                            {isUploadingSnapshot ? (
                              <>
                                <Spinner className="me-2 h-3.5 w-3.5" />
                                {t("sync:waitingSnapshot.preparing")}
                              </>
                            ) : (
                              <>
                                <Icons.Upload className="me-2 h-3.5 w-3.5" />
                                {t("sync:waitingSnapshot.speedUpSetup")}
                              </>
                            )}
                          </Button>
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              )}
              {!status.device ? (
                <Skeleton className="h-16 w-full rounded-lg" />
              ) : !isTrusted ? (
                <ConnectedDevicesList
                  onResetSync={() => actions.resetSync.mutateAsync()}
                  onLinkDevice={openPairingDialog}
                  mode="unpaired"
                  trustedDeviceCount={status.trustedDevices.length}
                />
              ) : (
                <>
                  <ConnectedDevicesList
                    onResetSync={handleResetSyncOrPromptDestructive}
                    onLinkDevice={openPairingDialog}
                    localCursor={localCursor}
                    hasUnsentLocalChanges={hasUnsentLocalChanges}
                  />
                  <div className="mt-4 border-t pt-3">
                    <button
                      type="button"
                      onClick={() => setShowTroubleshooting((open) => !open)}
                      aria-expanded={showTroubleshooting}
                      className="text-muted-foreground hover:text-foreground flex w-full items-center justify-between text-start text-xs font-medium"
                    >
                      <span>{t("sync:troubleshooting.heading")}</span>
                      <Icons.ChevronDown
                        className={`h-4 w-4 transition-transform ${showTroubleshooting ? "rotate-180" : ""}`}
                        aria-hidden="true"
                      />
                    </button>
                    {showTroubleshooting && (
                      <div className="mt-3 space-y-3 rounded-lg border p-3">
                        <p className="text-muted-foreground text-xs leading-relaxed">
                          {t("sync:troubleshooting.description")}
                        </p>
                        <div className="flex flex-wrap gap-2">
                          <Button
                            variant="outline"
                            size="sm"
                            onClick={() => setShowReportDialog(true)}
                          >
                            <Icons.Copy className="me-2 h-3.5 w-3.5" />
                            {t("sync:report.action")}
                          </Button>
                          {isPortfolioSyncEnabled && (
                            <Button
                              variant="outline"
                              size="sm"
                              onClick={() => void handleSetPortfolioSyncEnabled(false)}
                              disabled={
                                isUpdatingPortfolioConsent || portfolioResetPhase !== "idle"
                              }
                            >
                              {isUpdatingPortfolioConsent ? (
                                <>
                                  <Spinner className="me-2 h-3.5 w-3.5" />
                                  {t("sync:engine.updating")}
                                </>
                              ) : (
                                t("sync:engine.turnOffPortfolioSync")
                              )}
                            </Button>
                          )}
                          {isPortfolioSyncEnabled && !needsBootstrap && !hasUnfinishedRestore && (
                            <Button
                              variant="outline"
                              size="sm"
                              onClick={() => void handleUploadSnapshotNow()}
                              disabled={isUploadingSnapshot || portfolioResetPhase !== "idle"}
                            >
                              {isUploadingSnapshot ? (
                                <>
                                  <Spinner className="me-2 h-3.5 w-3.5" />
                                  {t("sync:waitingSnapshot.preparing")}
                                </>
                              ) : (
                                <>
                                  <Icons.Upload className="me-2 h-3.5 w-3.5" />
                                  {t("sync:troubleshooting.uploadFreshCopy")}
                                </>
                              )}
                            </Button>
                          )}
                          {isPortfolioSyncEnabled && !needsBootstrap && !hasUnfinishedRestore && (
                            <Button
                              variant="outline"
                              size="sm"
                              className="text-destructive hover:text-destructive"
                              onClick={() => setShowResetPortfolioDialog(true)}
                              disabled={isUploadingSnapshot || portfolioResetPhase !== "idle"}
                            >
                              <Icons.RefreshCw className="me-2 h-3.5 w-3.5" />
                              {t("sync:troubleshooting.resetSyncStream")}
                            </Button>
                          )}
                          {hasBrokerVaultV2 && actions.resetTrustRecoverable && (
                            <Button
                              variant="outline"
                              size="sm"
                              onClick={() => setShowRecoverableTrustResetDialog(true)}
                              disabled={
                                isResettingTrustRecoverable || portfolioResetPhase !== "idle"
                              }
                            >
                              <Icons.ShieldCheck className="me-2 h-3.5 w-3.5" />
                              {t("sync:trustReset.recoverableButton")}
                            </Button>
                          )}
                        </div>
                      </div>
                    )}
                  </div>
                </>
              )}
            </div>
          </CardContent>

          <AlertDialog
            open={showRecoverableTrustResetDialog}
            onOpenChange={(open) => {
              if (!open && isResettingTrustRecoverable) return;
              setShowRecoverableTrustResetDialog(open);
            }}
          >
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>{t("sync:trustReset.recoverableTitle")}</AlertDialogTitle>
                <AlertDialogDescription>
                  {t("sync:trustReset.recoverableDescription")}
                </AlertDialogDescription>
              </AlertDialogHeader>
              <ul className="text-muted-foreground space-y-2 text-start text-xs leading-relaxed">
                <li className="flex items-start gap-2">
                  <Icons.Check className="text-success mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{t("sync:trustReset.recoverableKeepsBrokers")}</span>
                </li>
                <li className="flex items-start gap-2">
                  <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{t("sync:trustReset.recoverableRePairOthers")}</span>
                </li>
                <li className="flex items-start gap-2">
                  <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{t("sync:trustReset.clearsCloudSync")}</span>
                </li>
                {brokerStatus && !brokerStatus.recent_auth_valid && (
                  <li className="text-warning flex items-start gap-2">
                    <Icons.ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span>{t("sync:trustReset.recentAuthRequired")}</span>
                  </li>
                )}
              </ul>
              <AlertDialogFooter>
                <AlertDialogCancel disabled={isResettingTrustRecoverable}>
                  {t("common:cancel")}
                </AlertDialogCancel>
                <Button
                  onClick={() => void handleRecoverableTrustResetConfirm()}
                  disabled={isResettingTrustRecoverable}
                >
                  {isResettingTrustRecoverable ? (
                    <>
                      <Spinner className="me-2 h-4 w-4" />
                      {t("sync:trustReset.resetting")}
                    </>
                  ) : (
                    t("sync:trustReset.recoverableConfirm")
                  )}
                </Button>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>

          <AlertDialog
            open={showResetPortfolioDialog}
            onOpenChange={(open) => {
              if (!open && portfolioResetPhase !== "idle") return;
              setShowResetPortfolioDialog(open);
            }}
          >
            <AlertDialogContent className="max-sm:bg-background/90 gap-8 text-center max-sm:start-4 max-sm:end-4 max-sm:top-auto max-sm:bottom-6 max-sm:w-auto max-sm:translate-x-0 max-sm:translate-y-0 max-sm:rounded-3xl max-sm:shadow-2xl max-sm:backdrop-blur-2xl sm:max-w-lg">
              <AlertDialogHeader className="items-center gap-4 px-8 text-center">
                <div className="text-warning-subtle-foreground flex h-14 w-14 items-center justify-center rounded-full bg-current/15">
                  <Icons.AlertTriangle className="h-6 w-6" />
                </div>
                <AlertDialogTitle className="text-center text-xl">
                  {t("sync:resetPortfolio.title")}
                </AlertDialogTitle>
                <AlertDialogDescription className="text-center text-sm">
                  {t("sync:resetPortfolio.description")}
                </AlertDialogDescription>
              </AlertDialogHeader>
              <ul className="text-muted-foreground space-y-2 px-4 text-start text-xs leading-relaxed">
                <li className="flex items-start gap-2">
                  <Icons.Check className="text-success mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{t("sync:resetPortfolio.keepsTrust")}</span>
                </li>
                <li className="flex items-start gap-2">
                  <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{t("sync:resetPortfolio.peersRefresh")}</span>
                </li>
              </ul>
              <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:justify-center max-sm:[&>button]:h-auto max-sm:[&>button]:min-h-11 max-sm:[&>button]:max-w-full max-sm:[&>button]:whitespace-normal">
                <Button
                  variant="ghost"
                  onClick={() => setShowResetPortfolioDialog(false)}
                  disabled={portfolioResetPhase !== "idle"}
                >
                  {t("common:cancel")}
                </Button>
                <Button
                  variant="destructive"
                  onClick={() => void handleResetPortfolioConfirm()}
                  disabled={portfolioResetPhase !== "idle"}
                >
                  {portfolioResetPhase === "resetting" ? (
                    <>
                      <Spinner className="me-2 h-4 w-4" />
                      {t("sync:resetPortfolio.resetting")}
                    </>
                  ) : portfolioResetPhase === "uploading" ? (
                    <>
                      <Spinner className="me-2 h-4 w-4" />
                      {t("sync:resetPortfolio.uploading")}
                    </>
                  ) : (
                    t("sync:resetPortfolio.confirm")
                  )}
                </Button>
              </div>
            </AlertDialogContent>
          </AlertDialog>
        </Card>
      </>
    );
  })();

  return (
    <>
      {card}
      {setupDialog}
      <RecoveryDialog open={showRecoveryDialog} onOpenChange={setShowRecoveryDialog} />
      <SyncReportDialog open={showReportDialog} onOpenChange={setShowReportDialog} />
      <AlertDialog
        open={showDestructiveTrustResetDialog}
        onOpenChange={(open) => {
          if (!open && isResettingTrustDestructive) return;
          setShowDestructiveTrustResetDialog(open);
        }}
      >
        <AlertDialogContent data-testid="destructive-trust-reset-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>{t("sync:trustReset.destructiveConfirmTitle")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("sync:trustReset.destructiveConfirmDescription")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {brokerStatus && !brokerStatus.destructive_reset_confirmation && (
            <p className="text-warning text-xs leading-relaxed">
              {t("sync:trustReset.recentAuthRequired")}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={isResettingTrustDestructive}>
              {t("common:cancel")}
            </AlertDialogCancel>
            <Button
              variant="destructive"
              onClick={() => void handleConfirmDestructiveTrustReset()}
              disabled={
                isResettingTrustDestructive || !brokerStatus?.destructive_reset_confirmation
              }
            >
              {isResettingTrustDestructive ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("sync:trustReset.resetting")}
                </>
              ) : (
                t("sync:trustReset.destructiveButton")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

// Keeps an unfinished restore reachable after its dialog was hidden or cancelled.
function RestoreBanner({
  operation,
  isStarting,
  onShow,
  onFinishSetup,
}: {
  operation: RestoreOperation;
  isStarting: boolean;
  onShow: () => void;
  onFinishSetup: () => void;
}) {
  const { t } = useTranslation();
  const needsAction =
    operation.phase === "awaiting_consent" ||
    operation.phase === "awaiting_source_confirmation" ||
    operation.phase === "failed" ||
    operation.phase === "cancelled";
  const description =
    operation.phase === "awaiting_source_confirmation"
      ? t("sync:restore.banner.needsSourceChoice")
      : operation.phase === "awaiting_consent"
        ? t("sync:restore.banner.needsApproval")
        : operation.phase === "failed"
          ? t("sync:restore.banner.failed")
          : operation.phase === "cancelled"
            ? t("sync:restore.banner.cancelled")
            : t("sync:restore.banner.running");
  return (
    <div
      className="bg-muted/60 text-muted-foreground mb-3 rounded-md px-3 py-3 text-xs"
      data-testid="restore-banner"
    >
      <div className="flex items-start gap-2">
        {needsAction ? (
          <Icons.AlertTriangle className="text-warning mt-0.5 h-3.5 w-3.5 shrink-0" />
        ) : (
          <Spinner className="mt-0.5 h-3.5 w-3.5 shrink-0" />
        )}
        <div className="min-w-0 flex-1">
          <p className="text-foreground font-medium">{t("sync:restore.banner.title")}</p>
          <p className="mt-1 leading-relaxed">{description}</p>
          <div className="mt-2">
            {operation.phase === "cancelled" ? (
              <Button size="sm" onClick={onFinishSetup} disabled={isStarting}>
                {t("sync:restore.finishSetup")}
              </Button>
            ) : (
              <Button size="sm" variant="outline" onClick={onShow}>
                {t("sync:restore.banner.show")}
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

// Prompt for untrusted device
function UntrustedDevicePrompt({
  onStartPairing,
  trustedDeviceCount,
}: {
  onStartPairing: () => void;
  trustedDeviceCount?: number;
}) {
  const { t } = useTranslation();
  return (
    <div className="flex flex-col items-center justify-center py-4 text-center sm:py-6">
      <div className="bg-muted/50 mb-3 rounded-full p-2.5 sm:mb-4 sm:p-3">
        <Icons.ShieldAlert className="h-5 w-5 opacity-60 sm:h-6 sm:w-6" />
      </div>
      <p className="text-foreground text-sm font-medium">{t("sync:untrusted.notConnectedYet")}</p>
      <p className="text-muted-foreground mt-1 max-w-xs text-xs">
        {trustedDeviceCount !== undefined && trustedDeviceCount > 0
          ? t("sync:untrusted.enterCodeFromDevices", { count: trustedDeviceCount })
          : t("sync:untrusted.enterCodeGeneric")}
      </p>
      <Button className="mt-3 sm:mt-4" onClick={onStartPairing}>
        <Icons.Link className="me-2 h-4 w-4" />
        {t("sync:untrusted.connectThisDevice")}
      </Button>
    </div>
  );
}

// Prompt for a device that lost its signing key while another trusted device can let it back in
function PairAgainPrompt({
  onPairAgain,
  isPending,
}: {
  onPairAgain: () => void;
  isPending: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div
      className="flex flex-col items-center justify-center py-4 text-center sm:py-6"
      data-testid="pair-again-prompt"
    >
      <div className="bg-warning-subtle mb-3 rounded-full p-2.5 sm:mb-4 sm:p-3">
        <Icons.AlertTriangle className="text-warning h-5 w-5 sm:h-6 sm:w-6" />
      </div>
      <p className="text-foreground text-sm font-medium">
        {t("connect:security.signingKeyMissingTitle")}
      </p>
      <p className="text-muted-foreground mt-1 max-w-xs text-xs">
        {t("sync:pairAgain.description")}
      </p>
      <Button className="mt-3 sm:mt-4" onClick={onPairAgain} disabled={isPending}>
        {isPending ? <Spinner className="me-2 h-4 w-4" /> : <Icons.Link className="me-2 h-4 w-4" />}
        {t("sync:pairAgain.button")}
      </Button>
    </div>
  );
}

// Prompt for orphaned state (keys exist but no trusted devices)
function OrphanedKeysPrompt({
  brokerStatus,
  onReinitialize,
  onDestructiveReset,
}: {
  brokerStatus?: BrokerageStatusResponse | null;
  onReinitialize: () => Promise<void>;
  onDestructiveReset?: (request: DestructiveTrustResetRequest) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [isReinitializing, setIsReinitializing] = useState(false);
  const [showConfirmDialog, setShowConfirmDialog] = useState(false);

  const hasBrokerVaultV2 = (brokerStatus?.vault_schema_version ?? 0) >= 2;
  const destructiveConfirmation = brokerStatus?.destructive_reset_confirmation ?? null;

  const handleConfirm = async () => {
    setIsReinitializing(true);
    try {
      if (hasBrokerVaultV2 && onDestructiveReset) {
        if (!destructiveConfirmation) {
          toast.error(t("sync:trustReset.recentAuthRequired"));
          return;
        }
        await onDestructiveReset({
          expectedVaultId: destructiveConfirmation.expected_vault_id,
          expectedRootEpoch: destructiveConfirmation.expected_root_epoch,
          expectedVaultRevision: destructiveConfirmation.expected_vault_revision,
          reason: "all_devices_lost",
        });
        toast.success(t("sync:trustReset.destructiveSuccessTitle"), {
          description: t("sync:trustReset.destructiveSuccessDescription"),
        });
      } else {
        await onReinitialize();
      }
      setShowConfirmDialog(false);
    } catch (err) {
      logSyncError("Reinitialize sync failed", err);
      toast.error(
        hasBrokerVaultV2
          ? t("sync:trustReset.destructiveFailedTitle")
          : t("sync:toasts.reinitFailed"),
        { description: userFacingSyncErrorMessage(err) },
      );
    } finally {
      setIsReinitializing(false);
    }
  };

  return (
    <>
      <div className="flex flex-col items-center justify-center py-4 text-center sm:py-6">
        <div className="bg-warning-subtle mb-3 rounded-full p-2.5 sm:mb-4 sm:p-3">
          <Icons.AlertTriangle className="text-warning h-5 w-5 sm:h-6 sm:w-6" />
        </div>
        <p className="text-foreground text-sm font-medium">
          {hasBrokerVaultV2
            ? t("sync:trustReset.destructiveTitle")
            : t("sync:orphaned.restoreTitle")}
        </p>
        <p className="text-muted-foreground mt-1 max-w-xs text-xs">
          {hasBrokerVaultV2
            ? t("sync:trustReset.destructiveDescription")
            : t("sync:orphaned.restoreDescription")}
        </p>
        {hasBrokerVaultV2 && !destructiveConfirmation && (
          <p className="text-warning mt-2 max-w-xs text-xs">
            {t("sync:trustReset.recentAuthRequired")}
          </p>
        )}
        <Button
          className="mt-3 sm:mt-4"
          variant={hasBrokerVaultV2 ? "destructive" : "outline"}
          onClick={() => setShowConfirmDialog(true)}
          disabled={isReinitializing || (hasBrokerVaultV2 && !destructiveConfirmation)}
        >
          <Icons.RefreshCw className="me-2 h-4 w-4" />
          {hasBrokerVaultV2
            ? t("sync:trustReset.destructiveButton")
            : t("sync:orphaned.restoreTitle")}
        </Button>
      </div>

      <AlertDialog open={showConfirmDialog} onOpenChange={setShowConfirmDialog}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {hasBrokerVaultV2
                ? t("sync:trustReset.destructiveConfirmTitle")
                : t("sync:orphaned.restoreTitle")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {hasBrokerVaultV2
                ? t("sync:trustReset.destructiveConfirmDescription")
                : t("sync:orphaned.confirmDescription")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={isReinitializing}>{t("common:cancel")}</AlertDialogCancel>
            <Button
              variant={hasBrokerVaultV2 ? "destructive" : "default"}
              onClick={() => void handleConfirm()}
              disabled={isReinitializing}
            >
              {isReinitializing ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {hasBrokerVaultV2
                    ? t("sync:trustReset.resetting")
                    : t("sync:orphaned.restarting")}
                </>
              ) : hasBrokerVaultV2 ? (
                t("sync:trustReset.destructiveButton")
              ) : (
                t("sync:orphaned.restoreTitle")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

// Whether a device counts as currently online based on last-seen time
function isLastSeenOnline(lastSeenAt: string | null): boolean {
  if (!lastSeenAt) return false;
  const diffMins = Math.floor((Date.now() - new Date(lastSeenAt).getTime()) / 60000);
  return diffMins < 5;
}

// Helper to format relative time
function formatLastSeen(lastSeenAt: string | null, t: TFunction): string {
  if (!lastSeenAt) return t("sync:status.never");
  const now = new Date();
  const lastSeen = new Date(lastSeenAt);
  const diffMs = now.getTime() - lastSeen.getTime();
  const diffMins = Math.floor(diffMs / 60000);

  if (diffMins < 5) return t("sync:status.online");
  if (diffMins < 60) return t("sync:status.minutesAgo", { count: diffMins });
  const diffHours = Math.floor(diffMins / 60);
  if (diffHours < 24) return t("sync:status.hoursAgo", { count: diffHours });
  const diffDays = Math.floor(diffHours / 24);
  return t("sync:status.daysAgo", { count: diffDays });
}

// Connected devices list component
function ConnectedDevicesList({
  onResetSync,
  onLinkDevice,
  mode = "trusted",
  trustedDeviceCount,
  localCursor = 0,
  hasUnsentLocalChanges = false,
}: {
  onResetSync: () => Promise<void>;
  onLinkDevice: () => void;
  mode?: "trusted" | "unpaired";
  trustedDeviceCount?: number;
  localCursor?: number;
  hasUnsentLocalChanges?: boolean;
}) {
  const { t } = useTranslation();
  const { data: devices, isLoading, error } = useDevices("my");

  if (isLoading) {
    return (
      <div className="space-y-2">
        <Skeleton className="h-14 w-full rounded-lg" />
        <Skeleton className="h-14 w-full rounded-lg" />
      </div>
    );
  }

  if (error || !devices) {
    return (
      <div className="flex flex-col items-center justify-center rounded-lg border p-6 text-center">
        <Icons.AlertCircle className="text-destructive mb-2 h-8 w-8 opacity-70" />
        <p className="text-sm font-medium">{t("sync:errorState.failedToLoadDevices")}</p>
        <p className="text-muted-foreground mt-1 text-xs">{t("sync:errorState.tryRefreshing")}</p>
      </div>
    );
  }

  if (mode === "unpaired" && devices.length === 0) {
    return (
      <UntrustedDevicePrompt
        onStartPairing={onLinkDevice}
        trustedDeviceCount={trustedDeviceCount}
      />
    );
  }

  // Sort: current device first, then by lastSeenAt (most recent first)
  const sortedDevices = [...devices].sort((a, b) => {
    if (a.isCurrent && !b.isCurrent) return -1;
    if (!a.isCurrent && b.isCurrent) return 1;
    const aTime = a.lastSeenAt ? new Date(a.lastSeenAt).getTime() : 0;
    const bTime = b.lastSeenAt ? new Date(b.lastSeenAt).getTime() : 0;
    return bTime - aTime;
  });

  const trustedDevices = devices.filter((d: Device) => d.trustState === "trusted");
  const isLastTrustedDevice = trustedDevices.length <= 1;
  const visibleDevices =
    mode === "unpaired" ? sortedDevices.filter((device) => !device.isCurrent) : sortedDevices;

  return (
    <div>
      {/* Devices list */}
      <div className="space-y-2">
        {mode === "unpaired" && <PairThisDeviceItem onPair={onLinkDevice} />}
        {visibleDevices.map((device) => (
          <DeviceCard
            key={device.id}
            device={device}
            isLastTrustedDevice={isLastTrustedDevice && device.trustState === "trusted"}
            onResetSync={onResetSync}
            onPair={onLinkDevice}
            localCursor={localCursor}
            hasUnsentLocalChanges={hasUnsentLocalChanges}
          />
        ))}
      </div>
    </div>
  );
}

function PairThisDeviceItem({ onPair }: { onPair: () => void }) {
  const { t } = useTranslation();
  const { clearSyncData } = useSyncActions();
  const [showResetAlert, setShowResetAlert] = useState(false);
  const [isResetting, setIsResetting] = useState(false);

  const handleDisconnect = async () => {
    setIsResetting(true);
    try {
      await clearSyncData.mutateAsync();
      setShowResetAlert(false);
    } catch (err) {
      logSyncError("Disconnect device failed", err);
      toast.error(t("sync:toasts.disconnectFailed"), {
        description: userFacingSyncErrorMessage(err),
      });
    } finally {
      setIsResetting(false);
    }
  };

  return (
    <>
      <div className="bg-muted/30 flex flex-col gap-3 rounded-lg border border-dashed p-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex min-w-0 flex-1 items-center gap-3">
          <Avatar className="h-9 w-9 shrink-0 rounded-lg">
            <AvatarFallback className="rounded-lg">
              <DevicesIcon weight="duotone" className="text-muted-foreground size-5" />
            </AvatarFallback>
          </Avatar>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <span className="truncate text-sm font-medium">{t("sync:status.thisDevice")}</span>
              <Badge variant="warning-subtle" className="text-2xs h-5 shrink-0">
                {t("sync:status.notConnected")}
              </Badge>
            </div>
            <div className="text-muted-foreground flex items-center gap-1 text-xs">
              <Icons.ShieldAlert className="text-warning h-3 w-3" />
              {t("sync:untrusted.connectToStartSyncing")}
            </div>
          </div>
        </div>
        <div className="flex items-center gap-2">
          <Button size="default" className="w-full shrink-0 sm:w-auto" onClick={onPair}>
            <Icons.Link className="me-2 h-4 w-4" />
            {t("sync:connect.connectThisDevice")}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  variant="ghost"
                  size="icon"
                  className="text-muted-foreground size-11 shrink-0 sm:size-8"
                />
              }
            >
              <Icons.MoreVertical className="h-4 w-4" />
              <span className="sr-only">{t("sync:section.options")}</span>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem
                onClick={() => setShowResetAlert(true)}
                className="text-destructive focus:text-destructive"
              >
                <Icons.LogOut className="me-2 h-4 w-4" />
                {t("sync:connect.disconnect")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      <AlertDialog open={showResetAlert} onOpenChange={setShowResetAlert}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("sync:disconnectDialog.title")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("sync:disconnectDialog.description")}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={isResetting}>{t("common:cancel")}</AlertDialogCancel>
            <Button variant="destructive" onClick={handleDisconnect} disabled={isResetting}>
              {isResetting ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("sync:disconnectDialog.disconnecting")}
                </>
              ) : (
                t("sync:disconnectDialog.disconnect")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

function SyncStatusDot({
  derived,
  hasEngineStatus,
}: {
  derived: DerivedDeviceSyncStatus;
  hasEngineStatus: boolean;
}) {
  const { t } = useTranslation();
  if (!hasEngineStatus) return null;

  const label = t(derived.labelKey);

  return (
    <TooltipProvider delay={300}>
      <Tooltip>
        <TooltipTrigger
          render={
            derived.busy && derived.tier !== "needs_you" ? (
              <span
                role="status"
                tabIndex={0}
                aria-label={label}
                className="inline-flex shrink-0 items-center"
              >
                <Spinner className="text-muted-foreground h-3 w-3 shrink-0" aria-hidden="true" />
              </span>
            ) : (
              <span
                role="status"
                tabIndex={0}
                aria-label={label}
                className={`inline-block h-2 w-2 shrink-0 rounded-full ${derived.dotClass}`}
              />
            )
          }
        />
        <TooltipContent side="inline-end" className="text-xs">
          {label}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

// Individual device card
function DeviceCard({
  device,
  isLastTrustedDevice,
  onResetSync,
  onPair,
  localCursor,
  hasUnsentLocalChanges,
}: {
  device: Device;
  isLastTrustedDevice: boolean;
  onResetSync: () => Promise<void>;
  onPair: () => void;
  localCursor: number;
  hasUnsentLocalChanges: boolean;
}) {
  const { t } = useTranslation();
  const localizationSettings = useLocalizationSettings();
  const renameDevice = useRenameDevice();
  const revokeDevice = useRevokeDevice();
  const { clearSyncData } = useSyncActions();

  const [isRenaming, setIsRenaming] = useState(false);
  const [newName, setNewName] = useState("");
  const [showUnpairAlert, setShowUnpairAlert] = useState(false);
  const [isUnpairing, setIsUnpairing] = useState(false);

  const platform = device.platform?.toLowerCase() || "unknown";
  const Icon = platformIcons[platform] || DesktopIcon;
  const isTrusted = device.trustState === "trusted";
  const isUntrusted = device.trustState === "untrusted";
  const isRevoked = device.trustState === "revoked";
  // Current device is always online, others show relative time
  const isOnline = device.isCurrent || isLastSeenOnline(device.lastSeenAt);
  const lastSeenText = device.isCurrent
    ? t("sync:status.online")
    : formatLastSeen(device.lastSeenAt, t);
  const peerProgressText = (() => {
    if (device.isCurrent || !isTrusted) return null;
    if (device.position != null && localCursor > 0) {
      if (device.position >= localCursor && !hasUnsentLocalChanges) {
        return t("sync:peerProgress.upToDate");
      }
      if (device.position < localCursor) {
        if (device.changesUpTo) {
          const parsedDate = new Date(device.changesUpTo);
          if (!Number.isNaN(parsedDate.getTime())) {
            return t("sync:peerProgress.catchUpDated", {
              time: formatDistanceToNow(parsedDate, localizationSettings, { addSuffix: true }),
            });
          }
        }
        return t("sync:peerProgress.catchUp");
      }
    }
    return null;
  })();

  const handleStartRename = () => {
    setNewName(device.displayName);
    setIsRenaming(true);
  };

  const handleRename = async () => {
    if (newName.trim() && newName !== device.displayName) {
      await renameDevice.mutateAsync({ deviceId: device.id, name: newName.trim() });
    }
    setIsRenaming(false);
  };

  const handleCancelRename = () => {
    setIsRenaming(false);
    setNewName("");
  };

  const handleUnpair = async () => {
    setIsUnpairing(true);
    try {
      if (isLastTrustedDevice) {
        await onResetSync();
      } else {
        await revokeDevice.mutateAsync(device.id);
        if (device.isCurrent) {
          await clearSyncData.mutateAsync();
        }
      }
      setShowUnpairAlert(false);
    } catch (err) {
      logSyncError("Unpair device failed", err);
      toast.error(t("sync:toasts.unpairFailed"), { description: userFacingSyncErrorMessage(err) });
    } finally {
      setIsUnpairing(false);
    }
  };

  return (
    <>
      <div className="hover:bg-muted/40 group flex items-center gap-4 rounded-xl border px-4 py-3 transition-colors">
        {/* Device icon with online indicator */}
        <div className="relative shrink-0">
          <div className="bg-muted flex size-9 items-center justify-center rounded-lg">
            <Icon weight="duotone" className="text-muted-foreground size-5" />
          </div>
          {isOnline && (
            <span className="border-background bg-success absolute -end-0.5 -bottom-0.5 h-3 w-3 rounded-full border-2" />
          )}
        </div>

        {/* Info */}
        <div className="min-w-0 flex-1">
          {isRenaming ? (
            <div className="flex items-center gap-2">
              <Input
                value={newName}
                onChange={(e) => setNewName(e.target.value)}
                aria-label={t("common:name")}
                className="h-7 w-full max-w-40 text-sm"
                maxLength={64}
                autoFocus
                onKeyDown={(e) => {
                  if (isKeyboardEventComposing(e.nativeEvent)) return;

                  if (e.key === "Enter") handleRename();
                  if (e.key === "Escape") handleCancelRename();
                }}
              />
              <Button
                size="icon"
                variant="ghost"
                className="size-11 shrink-0 sm:size-7"
                aria-label={t("common:save")}
                onClick={handleRename}
                disabled={renameDevice.isPending}
              >
                {renameDevice.isPending ? (
                  <Spinner className="h-3.5 w-3.5" />
                ) : (
                  <Icons.Check className="h-3.5 w-3.5" />
                )}
              </Button>
              <Button
                size="icon"
                variant="ghost"
                className="size-11 shrink-0 sm:size-7"
                aria-label={t("common:cancel")}
                onClick={handleCancelRename}
              >
                <Icons.Close className="h-3.5 w-3.5" />
              </Button>
            </div>
          ) : (
            <>
              <div className="flex items-baseline gap-1.5">
                <span className="truncate text-sm font-medium">{device.displayName}</span>
                {device.isCurrent && (
                  <span className="text-muted-foreground shrink-0 text-xs font-normal">
                    {t("sync:status.thisDeviceSuffix")}
                  </span>
                )}
              </div>
              <div className="text-muted-foreground mt-0.5 flex items-center gap-1 text-xs">
                {isTrusted && (
                  <>
                    <Icons.ShieldCheck className="text-success h-3 w-3" />
                    <span>{t("sync:status.connected")}</span>
                  </>
                )}
                {isUntrusted && (
                  <>
                    <Icons.ShieldAlert className="text-warning h-3 w-3" />
                    <span className="text-warning">{t("sync:status.needsSetup")}</span>
                  </>
                )}
                {isRevoked && (
                  <>
                    <Icons.XCircle className="h-3 w-3" />
                    <span>{t("sync:status.revoked")}</span>
                  </>
                )}
                {peerProgressText ? (
                  <>
                    <span className="text-muted-foreground/30 mx-0.5">·</span>
                    <span className="truncate">{peerProgressText}</span>
                  </>
                ) : (
                  !isOnline &&
                  !device.isCurrent && (
                    <>
                      <span className="text-muted-foreground/30 mx-0.5">·</span>
                      <span>{lastSeenText}</span>
                    </>
                  )
                )}
                {device.appVersion && (
                  <>
                    <span className="text-muted-foreground/30 mx-0.5">·</span>
                    <span>v{device.appVersion.replace(/^v/i, "")}</span>
                  </>
                )}
              </div>
            </>
          )}
        </div>

        {/* Right actions */}
        {!isRenaming && (
          <div className="flex shrink-0 items-center gap-2">
            {isUntrusted && !device.isCurrent && (
              <Button variant="outline" size="sm" onClick={onPair}>
                {t("sync:connect.pair")}
              </Button>
            )}

            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <Button
                    variant="ghost"
                    size="icon"
                    className="text-muted-foreground size-11 shrink-0 opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 max-md:opacity-100 sm:size-7"
                  />
                }
              >
                <Icons.MoreVertical className="h-4 w-4" />
                <span className="sr-only">{t("sync:section.deviceActions")}</span>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onClick={handleStartRename}>
                  <Icons.Pencil className="me-2 h-4 w-4" />
                  {t("sync:connect.rename")}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onClick={() => setShowUnpairAlert(true)}
                  className="text-destructive focus:text-destructive"
                >
                  <Icons.LogOut className="me-2 h-4 w-4" />
                  {device.isCurrent ? t("sync:connect.unpair") : t("sync:connect.revoke")}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        )}
      </div>

      {/* Unpair confirmation */}
      <AlertDialog open={showUnpairAlert} onOpenChange={setShowUnpairAlert}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {isLastTrustedDevice
                ? t("sync:unpairDialog.titleLast")
                : t("sync:unpairDialog.title")}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {isLastTrustedDevice
                ? t("sync:unpairDialog.descriptionLast")
                : t("sync:unpairDialog.description", { name: device.displayName })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={isUnpairing}>{t("common:cancel")}</AlertDialogCancel>
            <Button variant="destructive" onClick={handleUnpair} disabled={isUnpairing}>
              {isUnpairing ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("sync:unpairDialog.unpairing")}
                </>
              ) : (
                t("sync:unpairDialog.unpair")
              )}
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
