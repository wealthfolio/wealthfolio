import { cn } from "@/lib/utils";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { ActionConfirm, Icons, Spinner } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import type { BrokerUiState } from "../types";
import { useUpgradeBrokerVault } from "../hooks/use-broker-readiness";

interface BrokerReadinessBannerProps {
  uiState: BrokerUiState;
  /** Render with softer inset styling when nested inside a card. */
  embedded?: boolean;
  onRetryReadiness?: () => void;
  isRetryingReadiness?: boolean;
  onSetUpDeviceTrust?: () => void;
  isSettingUpTrust?: boolean;
  onRequestReauth?: () => void | Promise<void>;
  isRequestingReauth?: boolean;
  onOpenSettings?: () => void;
  /** Settings page only: brings the user to the device repair in Device Sync. */
  onRepairDevice?: () => void;
}

function DeletionBanner({
  failed,
  embedded,
  onOpenSettings,
}: {
  failed: boolean;
  embedded?: boolean;
  onOpenSettings?: () => void;
}) {
  const { t } = useTranslation();
  if (failed) {
    return (
      <Alert
        variant="destructive"
        role="alert"
        className={cn(embedded && "shadow-none")}
        data-testid="broker-deletion-failed-banner"
      >
        <Icons.AlertCircle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:deletion.failedTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:deletion.failedDescription")}</span>
          {onOpenSettings && (
            <Button
              size="sm"
              variant="outline"
              className="shrink-0 self-start sm:self-center"
              onClick={onOpenSettings}
            >
              {t("connect:security.openDeviceSettings")}
            </Button>
          )}
        </AlertDescription>
      </Alert>
    );
  }
  return (
    <Alert
      role="status"
      className={cn("bg-muted/30", embedded && "shadow-none")}
      data-testid="broker-deletion-pending-banner"
    >
      <Spinner className="h-4 w-4" aria-hidden="true" />
      <AlertTitle>{t("connect:deletion.pendingTitle")}</AlertTitle>
      <AlertDescription>{t("connect:deletion.pendingDescription")}</AlertDescription>
    </Alert>
  );
}

/**
 * Calm, non-circular readiness banner rendered on Connect & Settings pages whenever
 * broker connections require a security upgrade, device trust, fresh sign-in, or are
 * awaiting provider disconnection confirmation.
 */
export function BrokerReadinessBanner({
  uiState,
  embedded = false,
  onRetryReadiness,
  isRetryingReadiness = false,
  onSetUpDeviceTrust,
  isSettingUpTrust = false,
  onRequestReauth,
  isRequestingReauth = false,
  onOpenSettings,
  onRepairDevice,
}: BrokerReadinessBannerProps) {
  const { t } = useTranslation();
  const upgradeMutation = useUpgradeBrokerVault();
  const warningSurfaceClass = cn(
    "bg-warning-subtle/60 text-warning-subtle-foreground border-warning-subtle-border",
    embedded && "shadow-none",
  );
  const softSurfaceClass = cn("border-primary/20 bg-primary/5", embedded && "shadow-none");
  const mutedSurfaceClass = cn("bg-muted/40", embedded && "shadow-none");

  const renderStatusUnavailable = () => (
    <Alert
      role="status"
      className={mutedSurfaceClass}
      data-testid="broker-status-unavailable-banner"
    >
      <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
      <AlertTitle>{t("connect:security.statusUnavailableTitle")}</AlertTitle>
      <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <span>{t("connect:security.statusUnavailableDescription")}</span>
        {onRetryReadiness && (
          <Button
            size="sm"
            variant="outline"
            className="shrink-0 self-start sm:self-center"
            onClick={onRetryReadiness}
            disabled={isRetryingReadiness}
          >
            {isRetryingReadiness ? (
              <Spinner className="me-1.5 h-3.5 w-3.5" />
            ) : (
              <Icons.RefreshCw className="me-1.5 h-3.5 w-3.5" />
            )}
            {t("common:retry")}
          </Button>
        )}
      </AlertDescription>
    </Alert>
  );

  const { message, messageRequired: mandatory } = uiState;

  if (message === "disconnecting" || message === "disconnect_failed") {
    return (
      <DeletionBanner
        failed={message === "disconnect_failed"}
        embedded={embedded}
        onOpenSettings={onOpenSettings}
      />
    );
  }

  if (message === "status_unavailable") {
    return renderStatusUnavailable();
  }

  if (message === "upgrade") {
    return (
      <Alert
        role="status"
        variant="default"
        className={mandatory ? warningSurfaceClass : softSurfaceClass}
        data-testid={mandatory ? "broker-upgrade-mandatory-banner" : "broker-upgrade-soft-banner"}
      >
        <Icons.ShieldCheck className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>
          {mandatory
            ? t("connect:security.mandatoryTitle")
            : t("connect:security.upgradePromptTitle")}
        </AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>
            {mandatory
              ? t("connect:security.mandatoryDescription")
              : t("connect:security.upgradePromptDescription")}
          </span>
          <Button
            size="sm"
            className="shrink-0 self-start sm:self-center"
            onClick={() => upgradeMutation.mutate(undefined)}
            disabled={upgradeMutation.isPending}
          >
            {upgradeMutation.isPending ? (
              <>
                <Spinner className="me-2 h-3.5 w-3.5" />
                {t("connect:security.upgrading")}
              </>
            ) : mandatory ? (
              t("connect:security.upgradeSecurity")
            ) : (
              t("connect:security.continue")
            )}
          </Button>
        </AlertDescription>
      </Alert>
    );
  }

  if (message === "sign_in_to_upgrade") {
    return (
      <Alert
        role="status"
        variant="default"
        className={mandatory ? warningSurfaceClass : mutedSurfaceClass}
        data-testid={mandatory ? "broker-reauth-mandatory-banner" : "broker-reauth-soft-banner"}
      >
        <Icons.ShieldAlert className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>
          {mandatory
            ? t("connect:security.mandatoryTitle")
            : t("connect:security.upgradePromptTitle")}
        </AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>
            {mandatory
              ? t("connect:security.mandatoryDescription")
              : t("connect:security.reauthRequiredDescription")}
          </span>
          {onRequestReauth ? (
            <ActionConfirm
              handleConfirm={() => void onRequestReauth()}
              isPending={isRequestingReauth}
              confirmTitle={t("connect:security.reauthConfirmTitle")}
              confirmMessage={t("connect:security.reauthConfirmMessage")}
              confirmButtonText={t("connect:security.signInAgain")}
              pendingText={t("connect:account.signingOut")}
              cancelButtonText={t("common:cancel")}
              button={
                <Button
                  size="sm"
                  className="shrink-0 self-start sm:self-center"
                  disabled={isRequestingReauth}
                >
                  {mandatory
                    ? t("connect:security.upgradeSecurity")
                    : t("connect:security.continue")}
                </Button>
              }
            />
          ) : (
            onOpenSettings && (
              <Button
                size="sm"
                className="shrink-0 self-start sm:self-center"
                onClick={onOpenSettings}
              >
                {mandatory ? t("connect:security.upgradeSecurity") : t("connect:security.continue")}
              </Button>
            )
          )}
        </AlertDescription>
      </Alert>
    );
  }

  if (message === "set_up_trust") {
    // Only show "Security upgrade required" copy for genuine v1 -> v2 mandatory migrations
    // (launchPrompt === "required"). Existing v2 users signing in on a new device have nothing
    // to upgrade and should see evergreen device-trust copy instead.
    const isMandatoryV1Migration = mandatory && uiState.launchPrompt === "required";
    return (
      <Alert
        role="status"
        variant="default"
        className={isMandatoryV1Migration ? warningSurfaceClass : mutedSurfaceClass}
        data-testid={
          isMandatoryV1Migration ? "broker-trust-mandatory-banner" : "broker-trust-soft-banner"
        }
      >
        <Icons.ShieldAlert className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>
          {isMandatoryV1Migration
            ? t("connect:security.mandatoryTitle")
            : t("connect:security.trustNeededTitle")}
        </AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>
            {isMandatoryV1Migration
              ? t("connect:security.mandatoryDescription")
              : t("connect:security.trustNeededDescription")}
          </span>
          {onSetUpDeviceTrust ? (
            <Button
              size="sm"
              className="shrink-0 self-start sm:self-center"
              onClick={onSetUpDeviceTrust}
              disabled={isSettingUpTrust}
            >
              {isSettingUpTrust ? (
                <>
                  <Spinner className="me-2 h-3.5 w-3.5" />
                  {t("connect:security.settingUpTrust")}
                </>
              ) : (
                t("connect:security.setUpTrust")
              )}
            </Button>
          ) : (
            onOpenSettings && (
              <Button
                size="sm"
                className="shrink-0 self-start sm:self-center"
                onClick={onOpenSettings}
              >
                {t("connect:security.setUpTrust")}
              </Button>
            )
          )}
        </AlertDescription>
      </Alert>
    );
  }

  if (message === "signing_key_missing") {
    const onRepair = onRepairDevice ?? onOpenSettings;
    return (
      <Alert
        variant="destructive"
        role="alert"
        className={cn(embedded && "shadow-none")}
        data-testid="broker-signing-key-missing-banner"
      >
        <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:security.signingKeyMissingTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:security.signingKeyMissingDescription")}</span>
          {onRepair && (
            <Button
              size="sm"
              variant="outline"
              className="shrink-0 self-start sm:self-center"
              onClick={onRepair}
            >
              {t("connect:security.repairDevice")}
            </Button>
          )}
        </AlertDescription>
      </Alert>
    );
  }

  if (message === "device_revoked") {
    const onAction = onRepairDevice ?? onOpenSettings;
    return (
      <Alert
        variant="destructive"
        role="alert"
        className={cn(embedded && "shadow-none")}
        data-testid="broker-device-revoked-banner"
      >
        <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:security.deviceRevokedTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:security.deviceRevokedDescription")}</span>
          {onAction && (
            <Button
              size="sm"
              variant="outline"
              className="shrink-0 self-start sm:self-center"
              onClick={onAction}
            >
              {t("connect:security.openDeviceSettings")}
            </Button>
          )}
        </AlertDescription>
      </Alert>
    );
  }

  if (message === "key_outdated") {
    const onAction = onRepairDevice ?? onOpenSettings;
    return (
      <Alert
        variant="destructive"
        role="alert"
        className={cn(embedded && "shadow-none")}
        data-testid="broker-epoch-mismatch-banner"
      >
        <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:security.epochMismatchTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:security.epochMismatchDescription")}</span>
          {onAction && (
            <Button
              size="sm"
              variant="outline"
              className="shrink-0 self-start sm:self-center"
              onClick={onAction}
            >
              {t("connect:security.openDeviceSettings")}
            </Button>
          )}
        </AlertDescription>
      </Alert>
    );
  }

  return null;
}
