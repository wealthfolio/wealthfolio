import type { HouseholdPairingClaimResult } from "@/adapters";
import { backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useQueryClient } from "@tanstack/react-query";
import { Spinner } from "@wealthfolio/ui";
import { Button } from "@wealthfolio/ui/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@wealthfolio/ui/components/ui/dialog";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  useClaimHouseholdPartnerPairing,
  usePollHouseholdPartnerPairing,
} from "../hooks/use-household-sharing";

export interface ClaimPairingDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onShareBack?: (ownerUserId: string, ownerName: string) => void;
}

export function ClaimPairingDialog({ open, onOpenChange, onShareBack }: ClaimPairingDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const claimMutation = useClaimHouseholdPartnerPairing();

  const [inviteCode, setInviteCode] = useState("");
  const [claimed, setClaimed] = useState<HouseholdPairingClaimResult | null>(null);

  const pollQuery = usePollHouseholdPartnerPairing(
    claimed?.sessionId ?? null,
    open && Boolean(claimed),
  );

  useEffect(() => {
    if (!open) {
      setInviteCode("");
      setClaimed(null);
    }
  }, [open]);

  const ownerDisplay =
    claimed?.ownerName || claimed?.ownerEmail || t("connect:householdSharing.partnerFallback");
  const isActivated = Boolean(pollQuery.data?.activated);
  const pollStatus = pollQuery.data?.status ?? claimed?.status ?? "claimed";
  const isFailed =
    pollQuery.isError ||
    pollStatus === "expired" ||
    pollStatus === "cancelled" ||
    pollQuery.data?.grantState === "revoked";
  const isPairingInProgress = Boolean(claimed) && !isActivated && !isFailed;

  useEffect(() => {
    if (isActivated) {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
      toast({
        title: t("connect:householdSharing.toasts.paired", { name: ownerDisplay }),
        variant: "success",
      });
    }
  }, [isActivated, ownerDisplay, queryClient, t]);

  const handleClaim = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = inviteCode.trim();
    if (!trimmed) return;
    try {
      const result = await claimMutation.mutateAsync(trimmed);
      setClaimed(result);
    } catch {
      // Mutation onError already surfaces a translated toast.
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && isPairingInProgress) return;
        onOpenChange(nextOpen);
      }}
    >
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>
            {isActivated
              ? t("connect:householdSharing.claimDialog.connectedTitle")
              : t("connect:householdSharing.claimDialog.title")}
          </DialogTitle>
          <DialogDescription>
            {isActivated
              ? t("connect:householdSharing.claimDialog.connectedDescription", {
                  name: ownerDisplay,
                })
              : t("connect:householdSharing.claimDialog.description")}
          </DialogDescription>
        </DialogHeader>

        {claimed ? (
          <div className="space-y-4">
            {isActivated ? (
              <div className="bg-success/10 border-success/30 flex items-center gap-3 rounded-lg border p-4">
                <Icons.CheckCircle className="text-success h-5 w-5 shrink-0" />
                <p className="text-sm">
                  {t("connect:householdSharing.claimDialog.readyNotice", { name: ownerDisplay })}
                </p>
              </div>
            ) : isFailed ? (
              <div className="bg-destructive/10 border-destructive/30 flex items-center gap-3 rounded-lg border p-4">
                <Icons.AlertCircle className="text-destructive h-5 w-5 shrink-0" />
                <p className="text-sm">
                  {pollQuery.isError
                    ? backendErrorText(pollQuery.error, t)
                    : t("connect:householdSharing.pairing.expiredNotice")}
                </p>
              </div>
            ) : (
              <div className="bg-muted/40 flex items-center gap-3 rounded-lg border p-4 text-sm">
                <Spinner className="h-4 w-4 shrink-0" />
                <span>
                  {t("connect:householdSharing.claimDialog.waitingForPartner", {
                    name: ownerDisplay,
                  })}
                </span>
              </div>
            )}

            <DialogFooter className="gap-2">
              {isActivated && onShareBack && (
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => {
                    onOpenChange(false);
                    onShareBack(claimed.ownerUserId, ownerDisplay);
                  }}
                >
                  {t("connect:householdSharing.actions.shareBack")}
                </Button>
              )}
              <Button type="button" onClick={() => onOpenChange(false)}>
                {isActivated ? t("connect:householdSharing.actions.done") : t("common:close")}
              </Button>
            </DialogFooter>
          </div>
        ) : (
          <form onSubmit={(e) => void handleClaim(e)} className="space-y-4">
            <div className="space-y-1.5">
              <label htmlFor="household-invite-code" className="text-xs font-medium">
                {t("connect:householdSharing.claimDialog.codeLabel")}
              </label>
              <Input
                id="household-invite-code"
                value={inviteCode}
                onChange={(e) => setInviteCode(e.target.value)}
                placeholder="wf-share-v1:..."
                className="font-mono text-xs"
                autoComplete="off"
                spellCheck={false}
              />
            </div>

            <DialogFooter className="gap-2">
              <Button
                type="button"
                variant="outline"
                onClick={() => onOpenChange(false)}
                disabled={claimMutation.isPending}
              >
                {t("common:cancel")}
              </Button>
              <Button type="submit" disabled={claimMutation.isPending || !inviteCode.trim()}>
                {claimMutation.isPending && <Spinner className="me-2 h-4 w-4" />}
                {t("connect:householdSharing.claimDialog.submitButton")}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
