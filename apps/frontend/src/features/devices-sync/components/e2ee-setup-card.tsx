// E2EESetupCard
// Shows setup card for device sync (FRESH or REGISTERED+bootstrap state)
// One button: "Enable Device Sync" - handles enrollment + key init automatically
// ===============================================================================

import { DevicesIcon } from "@phosphor-icons/react/dist/csr/Devices";
import { Icons, Spinner } from "@wealthfolio/ui";
import { Alert, AlertDescription } from "@wealthfolio/ui/components/ui/alert";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card, CardContent } from "@wealthfolio/ui/components/ui/card";
import { useTranslation } from "react-i18next";
import { useSyncActions, useSyncStatus } from "../hooks";
import { SyncStates } from "../types";
import { logSyncError, userFacingSyncErrorMessage } from "../utils/error-messages";

interface E2EESetupCardProps {
  onPairingNeeded?: () => void;
  /** Fallback peer count from broker status when Rust FRESH state returns an empty device list. */
  knownTrustedDeviceCount?: number;
}

export function E2EESetupCard({
  onPairingNeeded,
  knownTrustedDeviceCount = 0,
}: E2EESetupCardProps) {
  const { t } = useTranslation();
  const { syncState, trustedDevices } = useSyncStatus();
  const { enableSync } = useSyncActions();
  const hasTrustedDevices = trustedDevices.length > 0 || knownTrustedDeviceCount > 0;
  const trustedDevicePreview = trustedDevices.slice(0, 3);

  const handleEnable = async () => {
    try {
      const result = await enableSync.mutateAsync({ portfolioSyncEnabled: false });
      if (result.needsPairing) {
        onPairingNeeded?.();
      }
    } catch (err) {
      logSyncError("Enable sync failed", err);
    }
  };

  // If in READY state, don't show this card
  if (syncState === SyncStates.READY) {
    return null;
  }

  return (
    <Card>
      <CardContent className="p-4">
        <div className="flex items-center gap-2">
          <div className="bg-muted flex h-8 w-8 shrink-0 items-center justify-center rounded-lg">
            <DevicesIcon weight="duotone" className="text-muted-foreground h-4 w-4" />
          </div>
          <h3 className="text-base font-semibold">{t("sync:section.connectedDevices")}</h3>
        </div>
        <div className="flex flex-col items-center justify-center py-6 text-center">
          <div className="bg-muted/50 mb-4 rounded-full p-3">
            <Icons.Shield className="h-6 w-6 opacity-60" />
          </div>
          <p className="text-foreground font-medium">
            {hasTrustedDevices
              ? t("sync:setup.connectToSync")
              : t("sync:setup.trustThisDeviceTitle")}
          </p>
          <p className="text-muted-foreground mt-1 max-w-sm text-xs">
            {hasTrustedDevices
              ? t("sync:setup.foundOtherDevices")
              : t("sync:setup.trustThisDeviceDescription")}
          </p>

          {trustedDevicePreview.length > 0 && (
            <div className="bg-muted/40 mt-3 w-full max-w-xs rounded-lg border px-3 py-2 text-start">
              <p className="text-xs font-medium">{t("sync:section.otherConnectedDevices")}</p>
              <ul className="text-muted-foreground mt-1 space-y-0.5 text-xs">
                {trustedDevicePreview.map((device) => (
                  <li key={device.id} className="truncate">
                    {device.name}
                  </li>
                ))}
                {trustedDevices.length > trustedDevicePreview.length && (
                  <li>
                    {t("sync:setup.morePreview", {
                      count: trustedDevices.length - trustedDevicePreview.length,
                    })}
                  </li>
                )}
              </ul>
            </div>
          )}

          {enableSync.error && (
            <Alert variant="destructive" className="mt-4">
              <AlertDescription>{userFacingSyncErrorMessage(enableSync.error)}</AlertDescription>
            </Alert>
          )}

          <Button onClick={handleEnable} disabled={enableSync.isPending} className="mt-4 min-w-50">
            {enableSync.isPending ? (
              <>
                <Spinner className="me-2 h-4 w-4" />
                {t("sync:setup.settingUp")}
              </>
            ) : (
              <>
                <Icons.Shield className="me-2 h-4 w-4" />
                {hasTrustedDevices
                  ? t("sync:setup.connectThisDevice")
                  : t("sync:setup.trustThisDevice")}
              </>
            )}
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}
