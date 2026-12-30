import { QueryKeys } from "@/lib/query-keys";
import { useQueryClient } from "@tanstack/react-query";
import { Button, Icons, Spinner } from "@wealthfolio/ui";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import {
  isBrokerMigrationPromptNeeded,
  useBrokerReadiness,
  useUpgradeBrokerVault,
} from "../hooks/use-broker-readiness";
import { hasBrokerSync } from "../lib/plan-capabilities";
import { useWealthfolioConnect } from "../providers/wealthfolio-connect-provider";

// At-most-once-per-app-launch tracking so dismissing "Later" stays quiet until next launch.
let dismissedPromptForLaunch = false;
let announcedSilentUpgradeForLaunch = false;

/** Reset module-level launch state (for unit tests). */
export function resetBrokerSecurityPromptLaunchState() {
  dismissedPromptForLaunch = false;
  announcedSilentUpgradeForLaunch = false;
}

/**
 * App-level broker security migration prompt.
 *
 * - When a trusted device has fresh sign-in (`< 10 min`) and `upgrade_eligible`, Rust
 *   upgrades Vault v1 -> v2 silently in place and this component shows one subtle toast.
 * - Soft mode (`vault_v2_required === false`): shown at most once per launch with
 *   `Continue` and `Later`. Choosing `Later` keeps the local portfolio usable and leaves
 *   a quiet reminder in Connect settings.
 * - Mandatory cutoff mode (`vault_v2_required === true`): switches copy to
 *   "Security upgrade required to continue syncing brokerages" with `Upgrade security`.
 */
export function BrokerSecurityLaunchPrompt() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { isEnabled, isConnected, userInfo, postLoginSyncRequest } = useWealthfolioConnect();
  const shouldCheck = isEnabled && isConnected && hasBrokerSync(userInfo);
  const readinessQuery = useBrokerReadiness({
    enabled: shouldCheck,
    allowSilentUpgrade: true,
  });
  const upgradeMutation = useUpgradeBrokerVault();
  const [dismissed, setDismissed] = useState(dismissedPromptForLaunch);
  const previousUserIdRef = useRef<string | null>(null);

  useEffect(() => {
    const currentUserId = userInfo?.id ?? null;
    if (!currentUserId) return;
    if (previousUserIdRef.current && previousUserIdRef.current !== currentUserId) {
      dismissedPromptForLaunch = false;
      announcedSilentUpgradeForLaunch = false;
      setDismissed(false);
    }
    previousUserIdRef.current = currentUserId;
  }, [userInfo?.id]);

  useEffect(() => {
    const data = readinessQuery.data;
    if (data?.silentUpgradeCompleted && !announcedSilentUpgradeForLaunch) {
      announcedSilentUpgradeForLaunch = true;
      toast.success(t("connect:security.upgradeSuccess"));
      // Cancel any in-flight non-silent readiness query so an earlier v1 response
      // cannot overwrite the cache, then seed the management cache directly.
      const upgradedReadiness = { ...data, silentUpgradeCompleted: false };
      void queryClient.cancelQueries({ queryKey: [QueryKeys.BROKER_READINESS, false] }).then(() => {
        queryClient.setQueryData([QueryKeys.BROKER_READINESS, false], upgradedReadiness);
      });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
    }
  }, [queryClient, readinessQuery.data, t]);

  const promptState = isBrokerMigrationPromptNeeded(readinessQuery.data);
  const open = shouldCheck && !postLoginSyncRequest && promptState.needed && !dismissed;

  const handleDismiss = () => {
    dismissedPromptForLaunch = true;
    setDismissed(true);
  };

  const handleContinue = async () => {
    const state = readinessQuery.data?.readiness.state;
    if (state === "upgrade_available") {
      try {
        await upgradeMutation.mutateAsync(undefined);
        handleDismiss();
      } catch {
        // Error toast handled by mutation
      }
      return;
    }
    handleDismiss();
    navigate("/settings/connect");
  };

  if (!open) return null;

  const mandatory = promptState.mandatory;

  return (
    <Dialog open={open} onOpenChange={(nextOpen) => !nextOpen && handleDismiss()}>
      <DialogContent className="sm:max-w-md" data-testid="broker-security-launch-prompt">
        <DialogHeader>
          <div className="mb-2 flex items-center gap-2">
            <div
              className={
                mandatory
                  ? "bg-warning-subtle text-warning-subtle-foreground flex h-9 w-9 shrink-0 items-center justify-center rounded-full"
                  : "bg-primary/10 text-primary flex h-9 w-9 shrink-0 items-center justify-center rounded-full"
              }
            >
              <Icons.ShieldCheck className="h-5 w-5" aria-hidden="true" />
            </div>
            <DialogTitle className="text-start">
              {mandatory
                ? t("connect:security.mandatoryTitle")
                : t("connect:security.upgradePromptTitle")}
            </DialogTitle>
          </div>
          <DialogDescription className="text-start">
            {mandatory
              ? t("connect:security.mandatoryDescription")
              : t("connect:security.upgradePromptDescription")}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className="gap-2 sm:justify-end">
          <Button variant="outline" onClick={handleDismiss} disabled={upgradeMutation.isPending}>
            {mandatory ? t("connect:security.notNow") : t("connect:security.later")}
          </Button>
          <Button onClick={() => void handleContinue()} disabled={upgradeMutation.isPending}>
            {upgradeMutation.isPending ? (
              <>
                <Spinner className="me-2 h-4 w-4" />
                {t("connect:security.upgrading")}
              </>
            ) : mandatory ? (
              t("connect:security.upgradeSecurity")
            ) : (
              t("connect:security.continue")
            )}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
