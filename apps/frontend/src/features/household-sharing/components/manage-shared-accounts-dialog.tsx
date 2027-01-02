import type {
  EligibleShareAccountDto,
  HouseholdPairingStartResult,
  PublisherAccountConfig,
  SharedAccountOwnership,
  SharedAccountSelectionInput,
} from "@/adapters";
import { backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useQueryClient } from "@tanstack/react-query";
import { Spinner, useAmountFormatting } from "@wealthfolio/ui";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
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
import { copyText } from "@wealthfolio/ui/lib/clipboard";
import { QRCodeSVG } from "qrcode.react";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  usePollHouseholdPartnerPairing,
  useStartHouseholdPartnerPairing,
  useUpdateHouseholdSharedAccounts,
} from "../hooks/use-household-sharing";

interface DraftAccountSelection {
  selected: boolean;
  label: string;
  ownership: SharedAccountOwnership;
}

export interface ManageSharedAccountsDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mode: "create" | "edit";
  partnerName: string;
  recipientUserId: string;
  grantId?: string;
  eligibleAccounts: EligibleShareAccountDto[];
  initialConfiguredAccounts?: PublisherAccountConfig[];
}

export function ManageSharedAccountsDialog({
  open,
  onOpenChange,
  mode,
  partnerName,
  recipientUserId,
  grantId,
  eligibleAccounts,
  initialConfiguredAccounts = [],
}: ManageSharedAccountsDialogProps) {
  const { t } = useTranslation();
  const { formatAmount } = useAmountFormatting();
  const queryClient = useQueryClient();

  const startPairing = useStartHouseholdPartnerPairing();
  const updateAccounts = useUpdateHouseholdSharedAccounts();

  const [drafts, setDrafts] = useState<Record<string, DraftAccountSelection>>({});
  const [pairingSession, setPairingSession] = useState<HouseholdPairingStartResult | null>(null);
  const [copied, setCopied] = useState(false);
  const initializedKeyRef = useRef<string | null>(null);

  const pollQuery = usePollHouseholdPartnerPairing(
    pairingSession?.sessionId ?? null,
    open && Boolean(pairingSession),
  );

  // Initialize draft state once per dialog open/target so parent re-renders or
  // background refetches do not wipe in-progress user selections or edits.
  const targetInitKey = open ? `${mode}:${recipientUserId}:${grantId ?? "new"}` : null;
  useEffect(() => {
    if (!targetInitKey) {
      initializedKeyRef.current = null;
      setPairingSession(null);
      setCopied(false);
      return;
    }
    if (initializedKeyRef.current === targetInitKey) {
      return;
    }
    initializedKeyRef.current = targetInitKey;

    const configuredById = new Map(initialConfiguredAccounts.map((a) => [a.localAccountId, a]));
    const next: Record<string, DraftAccountSelection> = {};
    for (const account of eligibleAccounts) {
      const existing = configuredById.get(account.id);
      next[account.id] = {
        selected: Boolean(existing),
        label: existing?.label || account.name,
        ownership: existing?.ownership ?? "owner",
      };
    }
    setDrafts(next);
  }, [targetInitKey, eligibleAccounts, initialConfiguredAccounts]);

  // Refresh the Shared Net Worth view as soon as pairing activates.
  useEffect(() => {
    if (pollQuery.data?.activated) {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOUSEHOLD_SHARED_NET_WORTH] });
      toast({
        title: t("connect:householdSharing.toasts.paired", { name: partnerName }),
        variant: "success",
      });
    }
  }, [pollQuery.data?.activated, queryClient, partnerName, t]);

  const selectedInputs = useMemo<SharedAccountSelectionInput[]>(() => {
    return eligibleAccounts
      .filter((acc) => drafts[acc.id]?.selected)
      .map((acc) => ({
        localAccountId: acc.id,
        label: (drafts[acc.id]?.label || acc.name).trim() || acc.name,
        ownership: drafts[acc.id]?.ownership ?? "owner",
      }));
  }, [eligibleAccounts, drafts]);

  const previewRows = useMemo(() => {
    const byId = new Map(eligibleAccounts.map((a) => [a.id, a]));
    return selectedInputs
      .map((sel) => {
        const account = byId.get(sel.localAccountId);
        if (!account) return null;
        return {
          ...sel,
          accountType: account.accountType,
          currency: account.currency,
          currentNetValue: account.currentNetValue,
          valuationStatus: account.valuationStatus,
        };
      })
      .filter((row): row is NonNullable<typeof row> => row !== null);
  }, [eligibleAccounts, selectedInputs]);

  const handleToggleAccount = (accountId: string, checked: boolean) => {
    setDrafts((prev) => {
      const current = prev[accountId];
      if (!current) return prev;
      return {
        ...prev,
        [accountId]: { ...current, selected: checked },
      };
    });
  };

  const handleLabelChange = (accountId: string, label: string) => {
    setDrafts((prev) => {
      const current = prev[accountId];
      if (!current) return prev;
      return {
        ...prev,
        [accountId]: { ...current, label },
      };
    });
  };

  const handleOwnershipChange = (accountId: string, ownership: SharedAccountOwnership) => {
    setDrafts((prev) => {
      const current = prev[accountId];
      if (!current) return prev;
      return {
        ...prev,
        [accountId]: { ...current, ownership },
      };
    });
  };

  const handleSubmit = async () => {
    try {
      if (mode === "edit" && grantId) {
        await updateAccounts.mutateAsync({ grantId, accounts: selectedInputs });
        onOpenChange(false);
        return;
      }

      const started = await startPairing.mutateAsync({
        recipientUserId,
        accounts: selectedInputs,
      });
      setPairingSession(started);
    } catch {
      // Mutation onError already surfaces a translated toast.
    }
  };

  const handleCopyInvite = async () => {
    if (!pairingSession) return;
    await copyText(pairingSession.inviteToken);
    setCopied(true);
    toast({ title: t("connect:householdSharing.pairing.copied") });
    setTimeout(() => setCopied(false), 2000);
  };

  const isBusy = startPairing.isPending || updateAccounts.isPending;
  const pairingStatus = pollQuery.data?.status ?? "open";
  const isPairingDone = Boolean(pollQuery.data?.activated);
  const isPairingFailed =
    pollQuery.isError ||
    pairingStatus === "expired" ||
    pairingStatus === "cancelled" ||
    pollQuery.data?.grantState === "revoked";
  const isPairingInProgress = Boolean(pairingSession) && !isPairingDone && !isPairingFailed;

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && isPairingInProgress) return;
        onOpenChange(nextOpen);
      }}
    >
      <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-xl">
        {pairingSession ? (
          <>
            <DialogHeader>
              <DialogTitle>
                {isPairingDone
                  ? t("connect:householdSharing.pairing.connectedTitle")
                  : t("connect:householdSharing.pairing.inviteTitle", { name: partnerName })}
              </DialogTitle>
              <DialogDescription>
                {isPairingDone
                  ? t("connect:householdSharing.pairing.connectedDescription", {
                      name: partnerName,
                    })
                  : t("connect:householdSharing.pairing.inviteDescription", {
                      name: partnerName,
                    })}
              </DialogDescription>
            </DialogHeader>

            {isPairingDone ? (
              <div className="bg-success/10 border-success/30 flex items-center gap-3 rounded-lg border p-4">
                <Icons.CheckCircle className="text-success h-5 w-5 shrink-0" />
                <div className="text-sm">
                  <p className="font-medium">
                    {t("connect:householdSharing.pairing.activeNotice", {
                      name: partnerName,
                    })}
                  </p>
                </div>
              </div>
            ) : isPairingFailed ? (
              <div className="bg-destructive/10 border-destructive/30 flex items-center gap-3 rounded-lg border p-4">
                <Icons.AlertCircle className="text-destructive h-5 w-5 shrink-0" />
                <p className="text-sm">
                  {pollQuery.isError
                    ? backendErrorText(pollQuery.error, t)
                    : t("connect:householdSharing.pairing.expiredNotice")}
                </p>
              </div>
            ) : (
              <div className="space-y-4">
                <div className="flex flex-col items-center gap-3 rounded-lg border bg-white p-4 dark:bg-white">
                  <QRCodeSVG
                    value={pairingSession.inviteToken}
                    size={176}
                    level="M"
                    marginSize={0}
                  />
                </div>

                <div className="space-y-1.5">
                  <p className="text-muted-foreground text-xs font-medium">
                    {t("connect:householdSharing.pairing.codeLabel")}
                  </p>
                  <div className="flex items-center gap-2">
                    <Input
                      readOnly
                      value={pairingSession.inviteToken}
                      className="font-mono text-xs"
                      aria-label={t("connect:householdSharing.pairing.codeLabel")}
                    />
                    <Button type="button" variant="outline" size="sm" onClick={handleCopyInvite}>
                      {copied ? (
                        <Icons.Check className="me-1.5 h-4 w-4" />
                      ) : (
                        <Icons.Copy className="me-1.5 h-4 w-4" />
                      )}
                      {copied
                        ? t("connect:householdSharing.actions.copied")
                        : t("connect:householdSharing.actions.copy")}
                    </Button>
                  </div>
                </div>

                <div className="text-muted-foreground flex items-center gap-2 text-xs">
                  <Spinner className="h-3.5 w-3.5 shrink-0" />
                  <span>
                    {pairingStatus === "claimed" || pairingStatus === "key_sent"
                      ? t("connect:householdSharing.pairing.statusSecuring", { name: partnerName })
                      : t("connect:householdSharing.pairing.statusWaiting", { name: partnerName })}
                  </span>
                </div>
              </div>
            )}

            <DialogFooter>
              <Button type="button" onClick={() => onOpenChange(false)}>
                {isPairingDone ? t("connect:householdSharing.actions.done") : t("common:close")}
              </Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>
                {mode === "edit"
                  ? t("connect:householdSharing.manageDialog.editTitle", { name: partnerName })
                  : t("connect:householdSharing.manageDialog.createTitle", { name: partnerName })}
              </DialogTitle>
              <DialogDescription>
                {t("connect:householdSharing.manageDialog.description")}
              </DialogDescription>
            </DialogHeader>

            <div className="space-y-4">
              {eligibleAccounts.length === 0 ? (
                <p className="text-muted-foreground py-6 text-center text-sm">
                  {t("connect:householdSharing.manageDialog.noEligibleAccounts")}
                </p>
              ) : (
                <div className="max-h-64 space-y-2 overflow-y-auto pe-1">
                  {eligibleAccounts.map((account) => {
                    const draft = drafts[account.id] ?? {
                      selected: false,
                      label: account.name,
                      ownership: "owner" as const,
                    };
                    const formattedValue =
                      account.currentNetValue !== null
                        ? formatAmount(Number(account.currentNetValue), account.currency)
                        : t("connect:householdSharing.status.unavailable");

                    return (
                      <div
                        key={account.id}
                        className="data-[selected=true]:border-primary/40 data-[selected=true]:bg-muted/30 rounded-lg border p-3 transition-colors"
                        data-selected={draft.selected}
                      >
                        <div className="flex items-start gap-3">
                          <Checkbox
                            id={`share-acc-${account.id}`}
                            checked={draft.selected}
                            onCheckedChange={(checked) =>
                              handleToggleAccount(account.id, checked === true)
                            }
                            className="mt-0.5"
                          />
                          <div className="min-w-0 flex-1 space-y-2">
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <label
                                htmlFor={`share-acc-${account.id}`}
                                className="flex min-w-0 cursor-pointer items-center gap-1.5 text-sm font-medium"
                              >
                                <span className="truncate">{account.name}</span>
                                <Badge variant="outline" className="text-2xs shrink-0">
                                  {account.currency}
                                </Badge>
                                {account.suggestedFromLegacy && (
                                  <Badge variant="secondary" className="text-2xs shrink-0">
                                    {t("connect:householdSharing.manageDialog.previouslyShared")}
                                  </Badge>
                                )}
                              </label>
                              <span className="text-muted-foreground shrink-0 text-xs font-medium tabular-nums">
                                {formattedValue}
                              </span>
                            </div>

                            {draft.selected && (
                              <div className="flex flex-col gap-2 pt-1 sm:flex-row sm:items-center">
                                <Input
                                  value={draft.label}
                                  onChange={(e) => handleLabelChange(account.id, e.target.value)}
                                  placeholder={account.name}
                                  maxLength={120}
                                  className="h-8 flex-1 text-xs"
                                  aria-label={t(
                                    "connect:householdSharing.manageDialog.sharedLabelAria",
                                    { name: account.name },
                                  )}
                                />
                                <div className="flex shrink-0 items-center gap-1">
                                  <Button
                                    type="button"
                                    size="sm"
                                    variant={draft.ownership === "owner" ? "secondary" : "ghost"}
                                    className="h-8 px-2.5 text-xs"
                                    onClick={() => handleOwnershipChange(account.id, "owner")}
                                  >
                                    {t("connect:householdSharing.ownership.personal")}
                                  </Button>
                                  <Button
                                    type="button"
                                    size="sm"
                                    variant={draft.ownership === "joint" ? "secondary" : "ghost"}
                                    className="h-8 px-2.5 text-xs"
                                    onClick={() => handleOwnershipChange(account.id, "joint")}
                                  >
                                    {t("connect:householdSharing.ownership.joint")}
                                  </Button>
                                </div>
                              </div>
                            )}
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}

              {/* Live preview of exact fields partner will receive */}
              <div className="bg-muted/40 space-y-2 rounded-lg border p-3">
                <div className="flex items-center justify-between gap-2">
                  <p className="text-xs font-medium">
                    {t("connect:householdSharing.manageDialog.previewTitle", {
                      name: partnerName,
                    })}
                  </p>
                  <Badge variant="outline" className="text-2xs">
                    {t("connect:householdSharing.manageDialog.previewCount", {
                      count: previewRows.length,
                    })}
                  </Badge>
                </div>
                <p className="text-muted-foreground text-xs">
                  {t("connect:householdSharing.manageDialog.previewPrivacyNote")}
                </p>
                {previewRows.length > 0 && (
                  <ul className="space-y-1 pt-1">
                    {previewRows.map((row) => (
                      <li
                        key={row.localAccountId}
                        className="flex items-center justify-between gap-2 text-xs"
                      >
                        <span className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate font-medium">{row.label}</span>
                          {row.ownership === "joint" && (
                            <Badge variant="secondary" className="text-2xs h-4 px-1.5">
                              {t("connect:householdSharing.ownership.joint")}
                            </Badge>
                          )}
                        </span>
                        <span className="shrink-0 tabular-nums">
                          {row.currentNetValue !== null
                            ? formatAmount(Number(row.currentNetValue), row.currency)
                            : t("connect:householdSharing.status.unavailable")}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>

            <DialogFooter className="gap-2">
              <Button
                type="button"
                variant="outline"
                onClick={() => onOpenChange(false)}
                disabled={isBusy}
              >
                {t("common:cancel")}
              </Button>
              <Button
                type="button"
                onClick={() => void handleSubmit()}
                disabled={isBusy || (mode === "create" && selectedInputs.length === 0)}
              >
                {isBusy && <Spinner className="me-2 h-4 w-4" />}
                {mode === "edit"
                  ? t("connect:householdSharing.manageDialog.saveButton")
                  : t("connect:householdSharing.manageDialog.continueButton")}
              </Button>
            </DialogFooter>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
