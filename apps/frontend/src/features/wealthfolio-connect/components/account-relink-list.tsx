import { AccountTypeIconTile } from "@/components/account-type-icon";
import { maskAccountNumber } from "@/lib/account-number";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { AccountType } from "@/lib/constants";
import type { Account, Institution } from "@/lib/types";
import { cn } from "@/lib/utils";
import { buttonVariants } from "@wealthfolio/ui";
import { Alert, AlertDescription, AlertTitle } from "@wealthfolio/ui/components/ui/alert";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Card } from "@wealthfolio/ui/components/ui/card";
import { Checkbox } from "@wealthfolio/ui/components/ui/checkbox";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Input } from "@wealthfolio/ui/components/ui/input";
import { Label } from "@wealthfolio/ui/components/ui/label";
import { RadioGroup, RadioGroupItem } from "@wealthfolio/ui/components/ui/radio-group";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@wealthfolio/ui/components/ui/select";
import { Spinner } from "@wealthfolio/ui/components/ui/spinner";
import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { toast } from "sonner";
import { usePreviewBrokerRelink, useResolveBrokerRelink } from "../hooks/use-broker-relink";
import { getConnectionName } from "../lib/connect-overview";
import { eligibleLocalAccountsForRelink, type RelinkTargetOption } from "../lib/relink-duplicate";
import type {
  BrokerAccount,
  BrokerConnection,
  BrokerConnectionBrokerage,
  BrokerRelinkAction,
  BrokerRelinkMatchReason,
  BrokerRelinkPreview,
  PendingBrokerRelink,
  ResolveBrokerRelinkResponse,
} from "../types";
import { BrokerageLogo } from "./brokerage-logo";

export interface ResolvedRelinkEntry {
  pending: PendingBrokerRelink;
  response: ResolveBrokerRelinkResponse;
  targetAccountName?: string;
}

interface AccountRelinkListProps {
  pendingRelinks: PendingBrokerRelink[];
  localAccounts: Account[];
  brokerAccounts?: BrokerAccount[];
  connections?: BrokerConnection[];
  platforms?: Institution[];
  /** Only Connect v2 in-app management supports skipping/excluding an account directly. */
  canManageConnections: boolean;
  resolvedEntries: ResolvedRelinkEntry[];
  onResolved: (entry: ResolvedRelinkEntry) => void;
}

interface PendingRelinkGroup {
  key: string;
  name: string;
  brokerage?: BrokerConnectionBrokerage;
  items: PendingBrokerRelink[];
}

interface DraftChoice {
  action: BrokerRelinkAction;
  targetAccountId: string;
  reactivateIfArchived: boolean;
  replaceExistingBinding: boolean;
  startDate: string;
}

const NO_CONNECTIONS: BrokerConnection[] = [];
const NO_PLATFORMS: Institution[] = [];
const NO_BROKER_ACCOUNTS: BrokerAccount[] = [];

const ACCOUNT_TYPE_LABEL_KEYS: Record<string, string> = {
  [AccountType.SECURITIES]: "settings:accounts_form_type_securities",
  [AccountType.CASH]: "settings:accounts_form_type_cash",
  [AccountType.CREDIT_CARD]: "settings:accounts_form_type_credit_card",
  [AccountType.CRYPTOCURRENCY]: "settings:accounts_form_type_crypto",
};

function matchReasonKey(reason: BrokerRelinkMatchReason): string {
  switch (reason) {
    case "institution_account_id":
      return "connect:relink.matchReason.institutionAccountId";
    case "institution_and_number":
      return "connect:relink.matchReason.institutionAndNumber";
    case "disconnected_institution_and_type":
      return "connect:relink.matchReason.disconnectedInstitutionAndType";
  }
}

function formatRelinkError(error: unknown, t: ReturnType<typeof useTranslation>["t"]): string {
  const normalized = backendError(error);
  if (normalized && normalized.errorCode !== "internal_error") {
    return backendErrorText(normalized, t);
  }
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }
  return t("connect:errors.unknown");
}

function formatTargetLabel(
  option: RelinkTargetOption,
  t: ReturnType<typeof useTranslation>["t"],
): string {
  const parts = [option.localAccountName];
  const masked = maskAccountNumber(option.accountNumber);
  if (masked) parts.push(masked);
  if (option.isRecommended) parts.push(t("connect:relink.recommended"));
  else if (option.isArchived) parts.push(t("connect:relink.archived"));
  else if (option.isCurrentlyConnected) parts.push(t("connect:relink.currentlyConnected"));
  return parts.join(" · ");
}

function RelinkPreviewPanel({ preview }: { preview: BrokerRelinkPreview }) {
  const { t } = useTranslation();

  return (
    <div
      className="bg-background/80 space-y-2.5 rounded-xl border p-3.5 text-xs"
      data-testid={`relink-preview-${preview.providerAccountId}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-foreground font-medium">
          {t("connect:relink.previewHeading", { name: preview.targetAccountName })}
        </span>
        <Badge variant="outline" className="text-2xs">
          {preview.trackingMode === "HOLDINGS"
            ? t("connect:newAccounts.holdings")
            : t("connect:newAccounts.transactions")}
        </Badge>
      </div>

      {!preview.providerReady ? (
        <p className="text-muted-foreground leading-relaxed">
          {t("connect:relink.previewNotReady")}
        </p>
      ) : preview.trackingMode === "HOLDINGS" ? (
        <p className="text-muted-foreground leading-relaxed">
          {t("connect:relink.previewHoldingsNote")}
          {preview.retainedOlderHistoryCount > 0 && (
            <>
              {" "}
              {t("connect:relink.retainedOlderCount", {
                count: preview.retainedOlderHistoryCount,
              })}
            </>
          )}
        </p>
      ) : (
        <div className="space-y-2">
          <ul className="space-y-1.5">
            <li className="flex items-center gap-2">
              <Icons.Check className="text-success size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.matchedExistingCount", {
                  count: preview.matchedExistingCount,
                })}
              </span>
            </li>
            <li className="flex items-center gap-2">
              <Icons.Plus className="text-primary size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.newTransactionsCount", { count: preview.newActivitiesCount })}
              </span>
            </li>
            {preview.preservedUserEditsCount > 0 && (
              <li className="flex items-center gap-2">
                <Icons.ShieldCheck className="text-success size-3.5 shrink-0" aria-hidden="true" />
                <span>
                  {t("connect:relink.preservedEditsCount", {
                    count: preview.preservedUserEditsCount,
                  })}
                </span>
              </li>
            )}
            {preview.retainedOlderHistoryCount > 0 && (
              <li className="flex items-center gap-2">
                <Icons.Clock
                  className="text-muted-foreground size-3.5 shrink-0"
                  aria-hidden="true"
                />
                <span>
                  {t("connect:relink.retainedOlderCount", {
                    count: preview.retainedOlderHistoryCount,
                  })}
                </span>
              </li>
            )}
          </ul>
          {preview.ambiguousDuplicatesCount > 0 && (
            <div className="bg-warning-subtle/50 text-warning-subtle-foreground flex items-center gap-2 rounded-lg px-2.5 py-2 font-medium">
              <Icons.AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
              <span>
                {t("connect:relink.possibleDuplicatesCount", {
                  count: preview.ambiguousDuplicatesCount,
                })}
              </span>
            </div>
          )}
        </div>
      )}

      {preview.coverageGapWarning && (
        <Alert variant="warning" className="py-2">
          <Icons.AlertTriangle className="size-3.5" aria-hidden="true" />
          <AlertDescription className="text-xs leading-relaxed">
            {preview.coverageGapWarning}
          </AlertDescription>
        </Alert>
      )}
    </div>
  );
}

function ResolvedRelinkCard({ entry }: { entry: ResolvedRelinkEntry }) {
  const { t } = useTranslation();
  const { pending, response, targetAccountName } = entry;
  const reconciliation = response.reconciliation;

  return (
    <Card
      className="border-success/30 bg-success-subtle/15 p-4"
      data-testid={`relink-summary-${pending.providerAccountId}`}
    >
      <div className="flex items-start gap-3">
        <div className="bg-success-subtle text-success-subtle-foreground mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-full">
          <Icons.Check className="size-4" aria-hidden="true" />
        </div>
        <div className="min-w-0 flex-1 space-y-2.5">
          <div>
            <p className="text-sm font-semibold">
              {response.action === "link_existing"
                ? t("connect:relink.summary.linkedTitle", {
                    brokerAccount: pending.name,
                    localAccount: targetAccountName ?? pending.name,
                  })
                : response.action === "create_new"
                  ? t("connect:relink.summary.createdTitle", { name: pending.name })
                  : t("connect:relink.summary.skippedTitle", { name: pending.name })}
            </p>
            {response.action === "create_new" && (
              <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                {t("connect:relink.summary.createdDescription")}
              </p>
            )}
            {response.action === "skip" && (
              <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                {t("connect:relink.summary.skippedDescription")}
              </p>
            )}
          </div>

          {response.action === "link_existing" && reconciliation && (
            <div className="space-y-2 text-xs">
              {!reconciliation.providerReady ? (
                <p className="text-muted-foreground leading-relaxed">
                  {t("connect:relink.previewNotReady")}
                </p>
              ) : reconciliation.holdingsUpdated ? (
                <p className="text-muted-foreground leading-relaxed">
                  {t("connect:relink.summary.holdingsRefreshed")}
                </p>
              ) : (
                <div className="space-y-2">
                  <ul className="space-y-1.5">
                    <li className="flex items-center gap-2">
                      <Icons.Check className="text-success size-3.5 shrink-0" aria-hidden="true" />
                      <span>
                        {t("connect:relink.matchedExistingCount", {
                          count: reconciliation.matchedExisting,
                        })}
                      </span>
                    </li>
                    <li className="flex items-center gap-2">
                      <Icons.Plus className="text-primary size-3.5 shrink-0" aria-hidden="true" />
                      <span>
                        {t("connect:relink.newTransactionsCount", {
                          count: reconciliation.newInserted,
                        })}
                      </span>
                    </li>
                    {reconciliation.preservedUserEdits > 0 && (
                      <li className="flex items-center gap-2">
                        <Icons.ShieldCheck
                          className="text-success size-3.5 shrink-0"
                          aria-hidden="true"
                        />
                        <span>
                          {t("connect:relink.preservedEditsCount", {
                            count: reconciliation.preservedUserEdits,
                          })}
                        </span>
                      </li>
                    )}
                  </ul>
                  {reconciliation.ambiguousStaged > 0 && (
                    <div className="bg-warning-subtle/50 text-warning-subtle-foreground flex items-center gap-2 rounded-lg px-2.5 py-2 font-medium">
                      <Icons.AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
                      <span>
                        {t("connect:relink.possibleDuplicatesCount", {
                          count: reconciliation.ambiguousStaged,
                        })}
                      </span>
                    </div>
                  )}
                </div>
              )}

              {reconciliation.warning && (
                <Alert variant="warning" className="py-2">
                  <Icons.AlertTriangle className="size-3.5" aria-hidden="true" />
                  <AlertDescription className="text-xs leading-relaxed">
                    {reconciliation.warning}
                  </AlertDescription>
                </Alert>
              )}
            </div>
          )}

          {response.localAccountId && (
            <div className="flex flex-col gap-2 pt-1 sm:flex-row sm:flex-wrap sm:items-center">
              {reconciliation && reconciliation.ambiguousStaged > 0 && (
                <Link
                  to={`/activities?account=${encodeURIComponent(response.localAccountId)}&needsReview=true`}
                  className={cn(
                    buttonVariants({ size: "sm" }),
                    "min-h-10 w-full sm:min-h-8 sm:w-auto",
                  )}
                >
                  {t("connect:relink.summary.reviewDuplicates", {
                    count: reconciliation.ambiguousStaged,
                  })}
                </Link>
              )}
              <Link
                to={`/accounts/${encodeURIComponent(response.localAccountId)}`}
                className={cn(
                  buttonVariants({ variant: "outline", size: "sm" }),
                  "min-h-10 w-full sm:min-h-8 sm:w-auto",
                )}
              >
                {t("connect:relink.summary.viewAccount")}
              </Link>
            </div>
          )}
        </div>
      </div>
    </Card>
  );
}

interface PendingRelinkRowProps {
  pending: PendingBrokerRelink;
  eligibleOptions: RelinkTargetOption[];
  canManageConnections: boolean;
  onResolved: (entry: ResolvedRelinkEntry) => void;
}

function PendingRelinkRow({
  pending,
  eligibleOptions,
  canManageConnections,
  onResolved,
}: PendingRelinkRowProps) {
  const { t } = useTranslation();
  const previewMutation = usePreviewBrokerRelink();
  const resolveMutation = useResolveBrokerRelink();

  const defaultTargetId = useMemo(() => {
    if (
      pending.recommendedAccountId &&
      eligibleOptions.some((o) => o.localAccountId === pending.recommendedAccountId)
    ) {
      return pending.recommendedAccountId;
    }
    return eligibleOptions[0]?.localAccountId ?? "";
  }, [eligibleOptions, pending.recommendedAccountId]);

  const defaultTarget = eligibleOptions.find((o) => o.localAccountId === defaultTargetId) ?? null;

  const [choice, setChoice] = useState<DraftChoice>(() => ({
    action: eligibleOptions.length > 0 ? "link_existing" : "create_new",
    targetAccountId: defaultTargetId,
    reactivateIfArchived: true,
    replaceExistingBinding: false,
    startDate: "",
  }));
  const [preview, setPreview] = useState<BrokerRelinkPreview | null>(null);
  const [showStartDate, setShowStartDate] = useState(false);
  const previewRequestSeqRef = useRef(0);

  const selectedTarget =
    eligibleOptions.find((o) => o.localAccountId === choice.targetAccountId) ??
    defaultTarget ??
    null;

  const effectiveTargetId = selectedTarget?.localAccountId ?? "";
  const matchingPreview = preview && preview.targetAccountId === effectiveTargetId ? preview : null;
  const isArchivedTarget = Boolean(selectedTarget?.isArchived || matchingPreview?.isArchivedTarget);
  const requiresReplaceConfirmation = Boolean(
    selectedTarget?.isCurrentlyConnected || matchingPreview?.replacesActiveConnection,
  );
  const isHoldingsTarget = selectedTarget?.trackingMode === "HOLDINGS";
  const maskedNumber = maskAccountNumber(pending.accountNumber);
  const typeLabelKey = ACCOUNT_TYPE_LABEL_KEYS[pending.accountType];
  const isBusy = resolveMutation.isPending;

  const handleActionChange = (nextAction: BrokerRelinkAction) => {
    setChoice((prev) => ({
      ...prev,
      action: nextAction,
    }));
  };

  const handleTargetChange = (nextTargetId: string) => {
    previewRequestSeqRef.current += 1;
    setPreview(null);
    setChoice((prev) => ({
      ...prev,
      targetAccountId: nextTargetId,
      reactivateIfArchived: true,
      replaceExistingBinding: false,
    }));
  };

  const handlePreview = async () => {
    if (!effectiveTargetId) return;
    const requestSeq = previewRequestSeqRef.current + 1;
    previewRequestSeqRef.current = requestSeq;
    try {
      const nextPreview = await previewMutation.mutateAsync({
        providerAccountId: pending.providerAccountId,
        targetAccountId: effectiveTargetId,
        startDate:
          !isHoldingsTarget && choice.startDate.trim() ? choice.startDate.trim() : undefined,
      });
      if (previewRequestSeqRef.current !== requestSeq) return;
      setPreview(nextPreview);
    } catch (error) {
      if (previewRequestSeqRef.current !== requestSeq) return;
      toast.error(t("connect:relink.previewFailed"), {
        description: formatRelinkError(error, t),
      });
    }
  };

  const handleConfirm = async () => {
    if (choice.action === "link_existing") {
      if (!effectiveTargetId) return;
      if (requiresReplaceConfirmation && !choice.replaceExistingBinding) return;
    }

    try {
      const response = await resolveMutation.mutateAsync({
        providerAccountId: pending.providerAccountId,
        action: choice.action,
        ...(choice.action === "link_existing"
          ? {
              targetAccountId: effectiveTargetId,
              reactivateIfArchived: isArchivedTarget ? choice.reactivateIfArchived : false,
              replaceExistingBinding: requiresReplaceConfirmation
                ? choice.replaceExistingBinding
                : false,
              startDate:
                !isHoldingsTarget && choice.startDate.trim() ? choice.startDate.trim() : undefined,
              syncAfterResolve: true,
            }
          : {}),
      });

      onResolved({
        pending,
        response,
        targetAccountName: selectedTarget?.localAccountName,
      });

      if (response.action === "link_existing") {
        toast.success(
          t("connect:relink.linkedToast", {
            name: selectedTarget?.localAccountName ?? pending.name,
          }),
        );
      } else if (response.action === "create_new") {
        toast.success(t("connect:relink.createdToast", { name: pending.name }));
      } else {
        toast.success(t("connect:relink.skippedToast", { name: pending.name }));
      }
    } catch (error) {
      toast.error(t("connect:relink.resolveFailed"), {
        description: formatRelinkError(error, t),
      });
    }
  };

  const canConfirm =
    !isBusy &&
    (choice.action !== "link_existing" ||
      (Boolean(effectiveTargetId) &&
        (!requiresReplaceConfirmation || choice.replaceExistingBinding)));

  const linkRadioId = `relink-action-link-${pending.providerAccountId}`;
  const createRadioId = `relink-action-create-${pending.providerAccountId}`;
  const skipRadioId = `relink-action-skip-${pending.providerAccountId}`;
  const reactivateCheckboxId = `relink-reactivate-${pending.providerAccountId}`;
  const replaceCheckboxId = `relink-replace-${pending.providerAccountId}`;
  const startDateInputId = `relink-start-date-${pending.providerAccountId}`;

  return (
    <li className="space-y-4 px-4 py-4" data-testid={`pending-relink-${pending.providerAccountId}`}>
      <div className="flex items-start gap-3">
        <AccountTypeIconTile
          accountType={pending.accountType}
          className="mt-0.5 size-9 shrink-0 rounded-lg [&>svg]:size-4.5"
        />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <p dir="auto" className="truncate text-sm font-semibold rtl:text-right">
              {pending.name}
            </p>
            {maskedNumber && (
              <span dir="ltr" className="text-muted-foreground text-xs tabular-nums">
                {maskedNumber}
              </span>
            )}
            {pending.isPaper && (
              <Badge variant="outline" className="text-2xs h-5">
                {t("connect:accounts.paper")}
              </Badge>
            )}
          </div>
          <p className="text-muted-foreground mt-0.5 text-xs">
            {[
              typeLabelKey ? t(typeLabelKey) : pending.accountType,
              pending.rawType,
              pending.currency,
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
        </div>
      </div>

      <div className="space-y-4 sm:ms-12">
        <RadioGroup
          value={choice.action}
          onValueChange={(value) => handleActionChange(value as BrokerRelinkAction)}
          className="space-y-2.5"
          disabled={isBusy}
        >
          {/* Option 1: Connect to an existing Wealthfolio account */}
          <div
            className={cn(
              "rounded-xl border p-3.5 transition-colors",
              choice.action === "link_existing"
                ? "border-primary/40 bg-muted/25"
                : "border-border hover:bg-muted/15",
            )}
          >
            <label htmlFor={linkRadioId} className="flex cursor-pointer items-start gap-3">
              <RadioGroupItem
                id={linkRadioId}
                value="link_existing"
                disabled={eligibleOptions.length === 0 || isBusy}
                className="mt-0.5"
              />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-medium">{t("connect:relink.linkExisting")}</span>
                  {pending.recommendedAccountId && (
                    <Badge className="bg-success-subtle text-success-subtle-foreground text-2xs h-5 font-medium">
                      {t("connect:relink.recommended")}
                    </Badge>
                  )}
                </div>
                <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                  {eligibleOptions.length > 0
                    ? t("connect:relink.linkExistingDescription")
                    : t("connect:relink.noEligibleAccounts", { currency: pending.currency })}
                </p>
              </div>
            </label>

            {choice.action === "link_existing" && eligibleOptions.length > 0 && (
              <div className="mt-3.5 space-y-3 ps-0 sm:ps-7">
                <div className="space-y-1.5">
                  <Label
                    htmlFor={`relink-target-${pending.providerAccountId}`}
                    className="text-muted-foreground text-xs font-medium"
                  >
                    {t("connect:relink.selectExistingAccount")}
                  </Label>
                  <Select
                    value={effectiveTargetId}
                    items={eligibleOptions.map((option) => ({
                      value: option.localAccountId,
                      label: formatTargetLabel(option, t),
                    }))}
                    onValueChange={(next) => {
                      if (next !== null) handleTargetChange(next);
                    }}
                    disabled={isBusy}
                  >
                    <SelectTrigger
                      id={`relink-target-${pending.providerAccountId}`}
                      data-testid={`relink-target-select-${pending.providerAccountId}`}
                      className="bg-background min-h-10 w-full sm:min-h-9"
                    >
                      <SelectValue placeholder={t("connect:relink.selectExistingAccount")} />
                    </SelectTrigger>
                    <SelectContent>
                      {eligibleOptions.map((option) => (
                        <SelectItem key={option.localAccountId} value={option.localAccountId}>
                          {formatTargetLabel(option, t)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  {selectedTarget?.candidate && (
                    <p className="text-muted-foreground flex items-center gap-1.5 text-xs">
                      <Icons.Check className="text-success size-3.5 shrink-0" aria-hidden="true" />
                      <span>{t(matchReasonKey(selectedTarget.candidate.reason))}</span>
                    </p>
                  )}
                </div>

                {isArchivedTarget && (
                  <div className="space-y-1.5">
                    <label
                      htmlFor={reactivateCheckboxId}
                      className="flex min-h-9 cursor-pointer items-center gap-2.5 text-xs"
                    >
                      <Checkbox
                        id={reactivateCheckboxId}
                        checked={choice.reactivateIfArchived}
                        disabled={isBusy}
                        onCheckedChange={(checked) =>
                          setChoice((prev) => ({
                            ...prev,
                            reactivateIfArchived: checked === true,
                          }))
                        }
                      />
                      <span>{t("connect:relink.reactivateArchived")}</span>
                    </label>
                    {!choice.reactivateIfArchived && (
                      <p className="text-muted-foreground ps-6 text-xs leading-relaxed">
                        {t("connect:relink.stayArchivedHint")}
                      </p>
                    )}
                  </div>
                )}

                {requiresReplaceConfirmation && (
                  <Alert variant="warning" className="py-2.5">
                    <Icons.AlertTriangle className="size-4" aria-hidden="true" />
                    <AlertTitle className="text-xs font-semibold">
                      {t("connect:relink.replaceConnectionWarningTitle")}
                    </AlertTitle>
                    <AlertDescription className="mt-1 space-y-2 text-xs leading-relaxed">
                      <p>{t("connect:relink.replaceConnectionWarningDescription")}</p>
                      <label
                        htmlFor={replaceCheckboxId}
                        className="text-foreground flex min-h-8 cursor-pointer items-center gap-2 font-medium"
                      >
                        <Checkbox
                          id={replaceCheckboxId}
                          checked={choice.replaceExistingBinding}
                          disabled={isBusy}
                          onCheckedChange={(checked) =>
                            setChoice((prev) => ({
                              ...prev,
                              replaceExistingBinding: checked === true,
                            }))
                          }
                        />
                        <span>{t("connect:relink.replaceConnectionConfirm")}</span>
                      </label>
                    </AlertDescription>
                  </Alert>
                )}

                {!isHoldingsTarget && (
                  <div>
                    <button
                      type="button"
                      onClick={() => setShowStartDate((open) => !open)}
                      className="text-muted-foreground hover:text-foreground inline-flex min-h-8 items-center gap-1.5 text-xs underline-offset-2 hover:underline"
                      disabled={isBusy}
                    >
                      <Icons.Calendar className="size-3.5 shrink-0" aria-hidden="true" />
                      <span>{t("connect:relink.startDateToggle")}</span>
                    </button>
                    {showStartDate && (
                      <div className="mt-2 space-y-1.5 sm:max-w-xs">
                        <Label htmlFor={startDateInputId} className="text-xs">
                          {t("connect:relink.startDateLabel")}
                        </Label>
                        <Input
                          id={startDateInputId}
                          type="date"
                          dir="ltr"
                          className="bg-background min-h-10 sm:min-h-9"
                          value={choice.startDate}
                          disabled={isBusy}
                          onChange={(e) => {
                            previewRequestSeqRef.current += 1;
                            setPreview(null);
                            setChoice((prev) => ({ ...prev, startDate: e.target.value }));
                          }}
                        />
                        <p className="text-muted-foreground text-xs leading-relaxed">
                          {t("connect:relink.startDateHelp")}
                        </p>
                      </div>
                    )}
                  </div>
                )}

                {matchingPreview && <RelinkPreviewPanel preview={matchingPreview} />}
              </div>
            )}
          </div>

          {/* Option 2: Add as a separate account */}
          <div
            className={cn(
              "rounded-xl border p-3.5 transition-colors",
              choice.action === "create_new"
                ? "border-primary/40 bg-muted/25"
                : "border-border hover:bg-muted/15",
            )}
          >
            <label htmlFor={createRadioId} className="flex cursor-pointer items-start gap-3">
              <RadioGroupItem id={createRadioId} value="create_new" className="mt-0.5" />
              <div className="min-w-0 flex-1">
                <span className="text-sm font-medium">{t("connect:relink.createSeparate")}</span>
                <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                  {t("connect:relink.createSeparateDescription")}
                </p>
              </div>
            </label>
          </div>

          {/* Option 3: Don't import (only available for Connect v2 in-app management) */}
          {canManageConnections && (
            <div
              className={cn(
                "rounded-xl border p-3.5 transition-colors",
                choice.action === "skip"
                  ? "border-primary/40 bg-muted/25"
                  : "border-border hover:bg-muted/15",
              )}
            >
              <label htmlFor={skipRadioId} className="flex cursor-pointer items-start gap-3">
                <RadioGroupItem id={skipRadioId} value="skip" className="mt-0.5" />
                <div className="min-w-0 flex-1">
                  <span className="text-sm font-medium">{t("connect:relink.skipAccount")}</span>
                  <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
                    {t("connect:relink.skipAccountDescription")}
                  </p>
                </div>
              </label>
            </div>
          )}
        </RadioGroup>

        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:items-center sm:justify-end">
          {choice.action === "link_existing" && eligibleOptions.length > 0 && (
            <Button
              type="button"
              variant="outline"
              className="min-h-10 w-full sm:min-h-9 sm:w-auto"
              onClick={() => void handlePreview()}
              disabled={previewMutation.isPending || isBusy || !effectiveTargetId}
            >
              {previewMutation.isPending ? (
                <>
                  <Spinner className="me-1.5 size-4" />
                  {t("connect:relink.previewing")}
                </>
              ) : (
                <>
                  <Icons.Eye className="me-1.5 size-4" />
                  {t("connect:relink.previewButton")}
                </>
              )}
            </Button>
          )}
          <Button
            type="button"
            className="min-h-10 w-full sm:min-h-9 sm:w-auto"
            onClick={() => void handleConfirm()}
            disabled={!canConfirm}
          >
            {isBusy ? (
              <>
                <Spinner className="me-1.5 size-4" />
                {t("connect:relink.applying")}
              </>
            ) : choice.action === "link_existing" ? (
              t("connect:relink.confirmLink")
            ) : choice.action === "create_new" ? (
              t("connect:relink.confirmCreate")
            ) : (
              t("connect:relink.confirmSkip")
            )}
          </Button>
        </div>
      </div>
    </li>
  );
}

/**
 * Pending broker accounts that match one or more existing local Wealthfolio accounts,
 * grouped by brokerage connection so users can connect without duplicating history.
 */
export function AccountRelinkList({
  pendingRelinks,
  localAccounts,
  brokerAccounts = NO_BROKER_ACCOUNTS,
  connections = NO_CONNECTIONS,
  platforms = NO_PLATFORMS,
  canManageConnections,
  resolvedEntries,
  onResolved,
}: AccountRelinkListProps) {
  const { t } = useTranslation();

  const activeProviderIds = useMemo(
    () =>
      new Set(
        brokerAccounts.map((acc) => acc.id?.trim()).filter((id): id is string => Boolean(id)),
      ),
    [brokerAccounts],
  );

  const groups = useMemo(() => {
    const connectionsById = new Map(connections.map((c) => [c.id, c]));
    const logoByPlatformId = new Map(platforms.map((p) => [p.id, p.logoUrl]));
    const fallbackName = t("connect:accounts.brokerFallback");
    const byKey = new Map<string, PendingRelinkGroup>();

    for (const item of pendingRelinks) {
      const connection = item.brokerageAuthorization
        ? connectionsById.get(item.brokerageAuthorization)
        : undefined;
      const name = connection
        ? getConnectionName(connection, fallbackName)
        : (item.institutionName ?? fallbackName);
      const key = connection?.id ?? name;
      const existing = byKey.get(key) ?? { key, name, items: [] };
      const storedLogo = item.platformId ? logoByPlatformId.get(item.platformId) : undefined;
      byKey.set(key, {
        ...existing,
        brokerage:
          existing.brokerage ??
          connection?.brokerage ??
          (storedLogo ? { aws_s3_logo_url: storedLogo } : undefined),
        items: [...existing.items, item],
      });
    }
    return [...byKey.values()];
  }, [pendingRelinks, connections, platforms, t]);

  return (
    <div className="space-y-4">
      {resolvedEntries.map((entry) => (
        <ResolvedRelinkCard key={entry.pending.providerAccountId} entry={entry} />
      ))}

      {groups.map((group) => (
        <Card key={group.key} className="overflow-hidden">
          <section aria-label={group.name}>
            <div className="flex min-h-14 items-center gap-3 border-b px-4 py-2">
              <BrokerageLogo brokerage={group.brokerage} name={group.name} />
              <div className="min-w-0 flex-1">
                <h2 dir="auto" className="truncate text-base font-semibold rtl:text-right">
                  {group.name}
                </h2>
                <p className="text-muted-foreground text-xs">
                  {t("connect:relink.groupSubtitle", { count: group.items.length })}
                </p>
              </div>
            </div>

            <ul className="divide-y">
              {group.items.map((pending) => (
                <PendingRelinkRow
                  key={pending.providerAccountId}
                  pending={pending}
                  eligibleOptions={eligibleLocalAccountsForRelink(
                    pending,
                    localAccounts,
                    activeProviderIds,
                  )}
                  canManageConnections={canManageConnections}
                  onResolved={onResolved}
                />
              ))}
            </ul>
          </section>
        </Card>
      ))}
    </div>
  );
}
