import type {
  HouseholdConvertedAccountView,
  HouseholdGrantView,
  HouseholdMemberStatus,
  PublisherAccountConfig,
} from "@/adapters";

const EMPTY_CONFIGURED_ACCOUNTS: PublisherAccountConfig[] = [];
import { Page, PageContent, PageHeader } from "@/components/page";
import { backendErrorText } from "@/lib/backend-error";
import { formatDistanceToNow } from "@/lib/utils";
import {
  ActionConfirm,
  buttonVariants,
  Spinner,
  useAmountFormatting,
  useLocalizationSettings,
} from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@wealthfolio/ui/components/ui/card";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router-dom";
import { ClaimPairingDialog } from "../components/claim-pairing-dialog";
import { ManageSharedAccountsDialog } from "../components/manage-shared-accounts-dialog";
import {
  useHouseholdSharedNetWorth,
  usePublishHouseholdSharedBalances,
  useRevokeHouseholdShareGrant,
} from "../hooks/use-household-sharing";

interface DialogTarget {
  mode: "create" | "edit";
  partnerName: string;
  recipientUserId: string;
  grantId?: string;
}

function SharedAccountRow({ account }: { account: HouseholdConvertedAccountView }) {
  const { t } = useTranslation();
  const { formatAmount } = useAmountFormatting();
  const localization = useLocalizationSettings();

  const nativeDisplay =
    account.nativeNetValue !== null
      ? formatAmount(Number(account.nativeNetValue), account.currency)
      : t("connect:householdSharing.status.unavailable");

  const convertedDisplay =
    account.convertedNetValue !== null
      ? formatAmount(Number(account.convertedNetValue), account.displayCurrency)
      : null;

  const showConvertedSeparately =
    convertedDisplay !== null &&
    account.currency.toUpperCase() !== account.displayCurrency.toUpperCase();

  const sourceUpdated = account.sourceAsOf
    ? formatDistanceToNow(new Date(account.sourceAsOf), localization, { addSuffix: true })
    : null;

  return (
    <div className="flex flex-col gap-1.5 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between">
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="truncate text-sm font-medium">{account.label}</span>
          {account.ownership === "joint" && (
            <Badge variant="secondary" className="text-2xs h-5 shrink-0">
              {t("connect:householdSharing.ownership.joint")}
            </Badge>
          )}
          {account.valuationStatus === "partial" && (
            <Badge
              variant="outline"
              className="text-warning border-warning/40 text-2xs h-5 shrink-0"
            >
              {t("connect:householdSharing.status.incomplete")}
            </Badge>
          )}
          {account.valuationStatus === "unavailable" && (
            <Badge
              variant="outline"
              className="text-destructive border-destructive/40 text-2xs h-5 shrink-0"
            >
              {t("connect:householdSharing.status.unavailable")}
            </Badge>
          )}
          {account.fxUnavailable && (
            <Badge
              variant="outline"
              className="text-warning border-warning/40 text-2xs h-5 shrink-0"
            >
              {t("connect:householdSharing.status.missingFx")}
            </Badge>
          )}
        </div>
        <div className="text-muted-foreground mt-0.5 flex flex-wrap items-center gap-x-1.5 text-xs">
          <span>{account.currency}</span>
          {sourceUpdated && (
            <>
              <span className="opacity-40">·</span>
              <span>{t("connect:householdSharing.status.asOf", { time: sourceUpdated })}</span>
            </>
          )}
        </div>
      </div>

      <div className="shrink-0 text-start sm:text-end">
        <p className="text-sm font-medium tabular-nums">{convertedDisplay ?? nativeDisplay}</p>
        {showConvertedSeparately && (
          <p className="text-muted-foreground text-xs tabular-nums">{nativeDisplay}</p>
        )}
      </div>
    </div>
  );
}

function GrantCard({
  grant,
  onEdit,
  onRevoke,
  onShareBack,
  isRevoking,
  canEdit,
  showShareBack,
}: {
  grant: HouseholdGrantView;
  onEdit?: () => void;
  onRevoke: () => Promise<void>;
  onShareBack?: () => void;
  isRevoking: boolean;
  canEdit: boolean;
  showShareBack: boolean;
}) {
  const { t } = useTranslation();
  const localization = useLocalizationSettings();

  const peerLabel =
    grant.peerName || grant.peerEmail || t("connect:householdSharing.partnerFallback");
  const lastUpdated = grant.lastPublishedAt
    ? formatDistanceToNow(new Date(grant.lastPublishedAt), localization, { addSuffix: true })
    : null;

  return (
    <div className="rounded-lg border">
      <div className="flex flex-col gap-3 border-b p-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <p className="truncate text-sm font-medium">{peerLabel}</p>
            {grant.state === "pending" && (
              <Badge variant="outline" className="text-2xs">
                {t("connect:householdSharing.status.pendingLink")}
              </Badge>
            )}
            {grant.state === "active" && grant.isStale && (
              <Badge variant="outline" className="text-warning border-warning/40 text-2xs">
                {t("connect:householdSharing.status.stale")}
              </Badge>
            )}
          </div>
          <p className="text-muted-foreground mt-0.5 text-xs">
            {grant.state === "pending"
              ? t("connect:householdSharing.status.awaitingPartnerAcceptance")
              : !grant.isCurrentDeviceBound
                ? t("connect:householdSharing.status.boundToOtherDevice")
                : grant.missingKey
                  ? t("connect:householdSharing.status.missingKeyOnDevice")
                  : grant.decryptionError
                    ? t("connect:householdSharing.status.unableToDecrypt")
                    : grant.awaitingFirstPublish
                      ? t("connect:householdSharing.status.awaitingFirstUpdate")
                      : lastUpdated
                        ? t("connect:householdSharing.status.updatedAgo", { time: lastUpdated })
                        : t("connect:householdSharing.status.active")}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {showShareBack && onShareBack && (
            <Button size="sm" variant="secondary" onClick={onShareBack}>
              {t("connect:householdSharing.actions.shareBack")}
            </Button>
          )}
          {canEdit && onEdit && (
            <Button size="sm" variant="outline" onClick={onEdit}>
              {t("connect:householdSharing.actions.editAccounts")}
            </Button>
          )}
          <ActionConfirm
            handleConfirm={onRevoke}
            isPending={isRevoking}
            confirmTitle={t("connect:householdSharing.revoke.confirmTitle")}
            confirmMessage={t("connect:householdSharing.revoke.confirmMessage", {
              name: peerLabel,
            })}
            confirmButtonText={t("connect:householdSharing.revoke.confirmButton")}
            pendingText={t("connect:householdSharing.revoke.revoking")}
            cancelButtonText={t("common:cancel")}
            confirmButtonVariant="destructive"
            button={
              <Button
                size="sm"
                variant="ghost"
                className="text-destructive hover:text-destructive"
                disabled={isRevoking}
              >
                {grant.direction === "outgoing"
                  ? t("connect:householdSharing.actions.stopSharing")
                  : t("connect:householdSharing.actions.stopReceiving")}
              </Button>
            }
          />
        </div>
      </div>

      {grant.accounts.length > 0 && (
        <div className="divide-y">
          {grant.accounts.map((acc) => (
            <SharedAccountRow key={acc.sharedAccountId} account={acc} />
          ))}
        </div>
      )}
    </div>
  );
}

export default function HouseholdSharingPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { formatAmount } = useAmountFormatting();

  const viewQuery = useHouseholdSharedNetWorth(true);
  const publishMutation = usePublishHouseholdSharedBalances();
  const revokeMutation = useRevokeHouseholdShareGrant();

  const [manageTarget, setManageTarget] = useState<DialogTarget | null>(null);
  const [claimOpen, setClaimOpen] = useState(false);

  const view = viewQuery.data;

  const otherMembers = useMemo<HouseholdMemberStatus[]>(() => {
    if (!view) return [];
    return view.members.filter((m) => !m.isCurrentUser);
  }, [view]);

  const outgoingByRecipientId = useMemo(() => {
    const map = new Map<string, HouseholdGrantView>();
    for (const g of view?.outgoingGrants ?? []) {
      map.set(g.peerUserId, g);
    }
    return map;
  }, [view?.outgoingGrants]);

  const activeEditGrant = useMemo(() => {
    if (!manageTarget?.grantId || !view) return undefined;
    return view.outgoingGrants.find((g) => g.grantId === manageTarget.grantId);
  }, [manageTarget?.grantId, view]);

  const handleRefresh = async () => {
    try {
      if (view?.enabled && view.eligiblePlan && view.isDeviceTrusted) {
        const hasBoundOutgoing = view.outgoingGrants.some(
          (g) => g.state === "active" && g.isCurrentDeviceBound,
        );
        if (hasBoundOutgoing) {
          await publishMutation.mutateAsync();
          return;
        }
      }
      await viewQuery.refetch();
    } catch {
      // Mutation onError already surfaces a translated toast.
    }
  };

  const handleShareBack = (ownerUserId: string, ownerName: string) => {
    setManageTarget({
      mode: "create",
      recipientUserId: ownerUserId,
      partnerName: ownerName || t("connect:householdSharing.partnerFallback"),
    });
  };

  const formatMoney = (value: string | null | undefined, currency: string) => {
    if (value === null || value === undefined) return "-";
    return formatAmount(Number(value), currency);
  };

  const isRefreshing = publishMutation.isPending || viewQuery.isFetching;

  return (
    <Page>
      <PageHeader
        heading={t("connect:householdSharing.pageTitle")}
        text={t("connect:householdSharing.pageSubtitle")}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => navigate("/connect")}>
              <Icons.ArrowLeft className="me-1.5 h-4 w-4 rtl:rotate-180" />
              {t("common:back")}
            </Button>
            {view?.enabled && view.eligiblePlan && view.isDeviceTrusted && (
              <Button variant="outline" size="sm" onClick={() => setClaimOpen(true)}>
                <Icons.KeyRound className="me-1.5 h-4 w-4" />
                {t("connect:householdSharing.actions.enterInviteCode")}
              </Button>
            )}
            <Button
              variant="outline"
              size="sm"
              onClick={() => void handleRefresh()}
              disabled={isRefreshing}
            >
              {isRefreshing ? (
                <Spinner className="me-1.5 h-4 w-4" />
              ) : (
                <Icons.Refresh className="me-1.5 h-4 w-4" />
              )}
              {t("connect:householdSharing.actions.refreshNow")}
            </Button>
          </div>
        }
      />

      <PageContent>
        <div className="mx-auto max-w-4xl space-y-6">
          {viewQuery.isLoading ? (
            <div className="space-y-4">
              <Skeleton className="h-32 w-full rounded-xl" />
              <Skeleton className="h-44 w-full rounded-xl" />
            </div>
          ) : viewQuery.isError ? (
            <Alert variant="destructive">
              <Icons.AlertCircle className="h-4 w-4" />
              <AlertTitle>{t("connect:householdSharing.loadErrorTitle")}</AlertTitle>
              <AlertDescription>{backendErrorText(viewQuery.error, t)}</AlertDescription>
            </Alert>
          ) : !view ? null : (
            <>
              {!view.enabled && (
                <Alert>
                  <Icons.Info className="h-4 w-4" />
                  <AlertTitle>{t("connect:householdSharing.disabledTitle")}</AlertTitle>
                  <AlertDescription>
                    {t("connect:householdSharing.disabledDescription")}
                  </AlertDescription>
                </Alert>
              )}

              {view.enabled && !view.eligiblePlan && (
                <Alert>
                  <Icons.AlertCircle className="h-4 w-4" />
                  <AlertTitle>{t("connect:householdSharing.planRequiredTitle")}</AlertTitle>
                  <AlertDescription>
                    {t("connect:householdSharing.planRequiredDescription")}
                  </AlertDescription>
                </Alert>
              )}

              {view.enabled && view.eligiblePlan && !view.isDeviceTrusted && (
                <Alert>
                  <Icons.Shield className="h-4 w-4" />
                  <AlertTitle>{t("connect:householdSharing.trustRequiredTitle")}</AlertTitle>
                  <AlertDescription className="space-y-2">
                    <p>{t("connect:householdSharing.trustRequiredDescription")}</p>
                    <Link
                      to="/settings/connect"
                      className={buttonVariants({ size: "sm", variant: "outline" })}
                    >
                      {t("connect:householdSharing.actions.setUpDeviceTrust")}
                    </Link>
                  </AlertDescription>
                </Alert>
              )}

              {/* Shared Net Worth Summary */}
              {view.enabled && view.eligiblePlan && (
                <Card>
                  <CardHeader className="pb-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <CardTitle className="text-base">
                        {t("connect:householdSharing.summary.title")}
                      </CardTitle>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {view.hasPartialValues && (
                          <Badge
                            variant="outline"
                            className="text-warning border-warning/40 text-xs"
                          >
                            {t("connect:householdSharing.status.incomplete")}
                          </Badge>
                        )}
                        {view.hasMissingFx && (
                          <Badge
                            variant="outline"
                            className="text-warning border-warning/40 text-xs"
                          >
                            {t("connect:householdSharing.status.missingFx")}
                          </Badge>
                        )}
                      </div>
                    </div>
                  </CardHeader>
                  <CardContent className="space-y-4">
                    <div>
                      <p className="text-3xl font-semibold tracking-tight tabular-nums">
                        {view.totalSharedNetWorth !== null
                          ? formatAmount(Number(view.totalSharedNetWorth), view.displayCurrency)
                          : t("connect:householdSharing.summary.noSharedBalancesYet")}
                      </p>
                      <p className="text-muted-foreground mt-1 text-xs">
                        {t("connect:householdSharing.summary.jointGuidance")}
                      </p>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      <div className="bg-muted/30 rounded-lg border p-3">
                        <p className="text-muted-foreground text-xs">
                          {t("connect:householdSharing.summary.yourShare")}
                        </p>
                        <p className="mt-1 text-lg font-medium tabular-nums">
                          {formatMoney(view.ownSharedSubtotal, view.displayCurrency)}
                        </p>
                      </div>
                      <div className="bg-muted/30 rounded-lg border p-3">
                        <p className="text-muted-foreground text-xs">
                          {t("connect:householdSharing.summary.partnerShare")}
                        </p>
                        <p className="mt-1 text-lg font-medium tabular-nums">
                          {formatMoney(view.partnerSharedSubtotal, view.displayCurrency)}
                        </p>
                      </div>
                      <div className="bg-muted/30 rounded-lg border p-3">
                        <p className="text-muted-foreground text-xs">
                          {t("connect:householdSharing.summary.jointShare")}
                        </p>
                        <p className="mt-1 text-lg font-medium tabular-nums">
                          {formatMoney(view.jointSharedSubtotal, view.displayCurrency)}
                        </p>
                      </div>
                    </div>
                  </CardContent>
                </Card>
              )}

              {/* Outgoing Sharing Section */}
              <Card>
                <CardHeader className="pb-3">
                  <CardTitle className="text-base">
                    {t("connect:householdSharing.outgoing.title")}
                  </CardTitle>
                </CardHeader>
                <CardContent className="space-y-3">
                  {otherMembers.length === 0 ? (
                    <p className="text-muted-foreground text-sm">
                      {t("connect:householdSharing.outgoing.noOtherMembers")}
                    </p>
                  ) : (
                    otherMembers.map((member) => {
                      const memberLabel =
                        member.fullName ||
                        member.email ||
                        t("connect:householdSharing.partnerFallback");
                      const existingGrant = outgoingByRecipientId.get(member.id);

                      if (existingGrant) {
                        return (
                          <GrantCard
                            key={existingGrant.grantId}
                            grant={existingGrant}
                            canEdit={
                              view.enabled &&
                              view.eligiblePlan &&
                              view.isDeviceTrusted &&
                              existingGrant.state === "active" &&
                              existingGrant.isCurrentDeviceBound
                            }
                            showShareBack={false}
                            isRevoking={revokeMutation.isPending}
                            onEdit={() =>
                              setManageTarget({
                                mode: "edit",
                                recipientUserId: member.id,
                                partnerName: memberLabel,
                                grantId: existingGrant.grantId,
                              })
                            }
                            onRevoke={async () => {
                              await revokeMutation.mutateAsync({
                                grantId: existingGrant.grantId,
                                reason: "user_revoked",
                              });
                            }}
                          />
                        );
                      }

                      return (
                        <div
                          key={member.id}
                          className="flex flex-col gap-3 rounded-lg border p-3 sm:flex-row sm:items-center sm:justify-between"
                        >
                          <div className="min-w-0">
                            <p className="truncate text-sm font-medium">{memberLabel}</p>
                            <p className="text-muted-foreground text-xs">
                              {member.hasTrustedDevice
                                ? t("connect:householdSharing.outgoing.readyToShare")
                                : t("connect:householdSharing.outgoing.partnerNeedsTrust")}
                            </p>
                          </div>
                          <Button
                            size="sm"
                            disabled={
                              !view.enabled ||
                              !view.eligiblePlan ||
                              !view.isDeviceTrusted ||
                              !member.hasTrustedDevice
                            }
                            onClick={() =>
                              setManageTarget({
                                mode: "create",
                                recipientUserId: member.id,
                                partnerName: memberLabel,
                              })
                            }
                          >
                            {t("connect:householdSharing.actions.shareBalances")}
                          </Button>
                        </div>
                      );
                    })
                  )}
                </CardContent>
              </Card>

              {/* Incoming Sharing Section */}
              <Card>
                <CardHeader className="pb-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <CardTitle className="text-base">
                      {t("connect:householdSharing.incoming.title")}
                    </CardTitle>
                    {view.enabled && view.eligiblePlan && view.isDeviceTrusted && (
                      <Button size="sm" variant="outline" onClick={() => setClaimOpen(true)}>
                        {t("connect:householdSharing.actions.enterInviteCode")}
                      </Button>
                    )}
                  </div>
                </CardHeader>
                <CardContent className="space-y-3">
                  {view.incomingGrants.length === 0 ? (
                    <p className="text-muted-foreground text-sm">
                      {t("connect:householdSharing.incoming.empty")}
                    </p>
                  ) : (
                    view.incomingGrants.map((grant) => {
                      const hasReciprocal = outgoingByRecipientId.has(grant.peerUserId);
                      const partnerLabel =
                        grant.peerName ||
                        grant.peerEmail ||
                        t("connect:householdSharing.partnerFallback");
                      return (
                        <GrantCard
                          key={grant.grantId}
                          grant={grant}
                          canEdit={false}
                          showShareBack={
                            view.enabled &&
                            view.eligiblePlan &&
                            view.isDeviceTrusted &&
                            grant.state === "active" &&
                            !hasReciprocal
                          }
                          isRevoking={revokeMutation.isPending}
                          onShareBack={() =>
                            setManageTarget({
                              mode: "create",
                              recipientUserId: grant.peerUserId,
                              partnerName: partnerLabel,
                            })
                          }
                          onRevoke={async () => {
                            await revokeMutation.mutateAsync({
                              grantId: grant.grantId,
                              reason: "recipient_revoked",
                            });
                          }}
                        />
                      );
                    })
                  )}
                </CardContent>
              </Card>
            </>
          )}
        </div>
      </PageContent>

      {manageTarget && view && (
        <ManageSharedAccountsDialog
          open={Boolean(manageTarget)}
          onOpenChange={(open) => {
            if (!open) setManageTarget(null);
          }}
          mode={manageTarget.mode}
          partnerName={manageTarget.partnerName}
          recipientUserId={manageTarget.recipientUserId}
          grantId={manageTarget.grantId}
          eligibleAccounts={view.eligibleAccounts}
          initialConfiguredAccounts={
            activeEditGrant?.configuredAccounts ?? EMPTY_CONFIGURED_ACCOUNTS
          }
        />
      )}

      <ClaimPairingDialog
        open={claimOpen}
        onOpenChange={setClaimOpen}
        onShareBack={handleShareBack}
      />
    </Page>
  );
}
