import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { ActionConfirm, Icons, Spinner } from "@wealthfolio/ui";
import { useTranslation } from "react-i18next";
import type { BrokerDeletionStatus, BrokerReadinessResponse } from "../types";
import { useUpgradeBrokerVault } from "../hooks/use-broker-readiness";

interface BrokerReadinessBannerProps {
  readinessResponse?: BrokerReadinessResponse | null;
  isReadinessError?: boolean;
  onRetryReadiness?: () => void;
  isRetryingReadiness?: boolean;
  onSetUpDeviceTrust?: () => void;
  isSettingUpTrust?: boolean;
  onRequestReauth?: () => void | Promise<void>;
  isRequestingReauth?: boolean;
  onOpenSettings?: () => void;
}

function DeletionBanner({
  status,
  onOpenSettings,
}: {
  status: BrokerDeletionStatus;
  onOpenSettings?: () => void;
}) {
  const { t } = useTranslation();
  if (status === "failed") {
    return (
      <Alert variant="destructive" role="alert" data-testid="broker-deletion-failed-banner">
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
    <Alert role="status" className="bg-muted/30" data-testid="broker-deletion-pending-banner">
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
  readinessResponse,
  isReadinessError = false,
  onRetryReadiness,
  isRetryingReadiness = false,
  onSetUpDeviceTrust,
  isSettingUpTrust = false,
  onRequestReauth,
  isRequestingReauth = false,
  onOpenSettings,
}: BrokerReadinessBannerProps) {
  const { t } = useTranslation();
  const upgradeMutation = useUpgradeBrokerVault();

  const renderStatusUnavailable = () => (
    <Alert role="status" className="bg-muted/30" data-testid="broker-status-unavailable-banner">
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

  if (!readinessResponse) {
    return isReadinessError ? renderStatusUnavailable() : null;
  }

  const { readiness, status } = readinessResponse;

  // Deletion banners remain visible even if the brokerage subscription has expired.
  if (
    status?.deletion_status === "pending" ||
    status?.deletion_status === "requested" ||
    status?.deletion_status === "failed"
  ) {
    return <DeletionBanner status={status.deletion_status} onOpenSettings={onOpenSettings} />;
  }

  if (readiness.state === "pending_deletion") {
    return <DeletionBanner status={readiness.status} onOpenSettings={onOpenSettings} />;
  }

  if (readiness.state === "offline" || readiness.state === "provider_failure") {
    return renderStatusUnavailable();
  }

  if (readiness.state === "upgrade_available") {
    const mandatory = readiness.mandatory;
    return (
      <Alert
        role="status"
        variant={mandatory ? "destructive" : "default"}
        className={mandatory ? undefined : "border-primary/20 bg-primary/5"}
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

  if (readiness.state === "recent_auth_required" && status?.vault_schema_version !== 0) {
    const mandatory = readiness.mandatory;
    return (
      <Alert
        role="status"
        variant={mandatory ? "destructive" : "default"}
        className={
          mandatory
            ? undefined
            : "bg-warning-subtle text-warning-subtle-foreground border-warning-subtle-border"
        }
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

  if (
    readiness.state === "trust_required" &&
    readiness.vault_schema_version > 0 &&
    (readiness.mandatory || readiness.active_connection_count > 0)
  ) {
    const mandatory = readiness.mandatory;
    return (
      <Alert
        role="status"
        variant={mandatory ? "destructive" : "default"}
        className={
          mandatory
            ? undefined
            : "bg-warning-subtle text-warning-subtle-foreground border-warning-subtle-border"
        }
        data-testid={mandatory ? "broker-trust-mandatory-banner" : "broker-trust-soft-banner"}
      >
        <Icons.ShieldAlert className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>
          {mandatory
            ? t("connect:security.mandatoryTitle")
            : t("connect:security.trustNeededTitle")}
        </AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>
            {mandatory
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

  if (readiness.state === "device_revoked") {
    return (
      <Alert variant="destructive" role="alert" data-testid="broker-device-revoked-banner">
        <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:security.deviceRevokedTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:security.deviceRevokedDescription")}</span>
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

  if (readiness.state === "root_epoch_mismatch") {
    return (
      <Alert variant="destructive" role="alert" data-testid="broker-epoch-mismatch-banner">
        <Icons.AlertTriangle className="h-4 w-4" aria-hidden="true" />
        <AlertTitle>{t("connect:security.epochMismatchTitle")}</AlertTitle>
        <AlertDescription className="mt-1 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <span>{t("connect:security.epochMismatchDescription")}</span>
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

  return null;
}
