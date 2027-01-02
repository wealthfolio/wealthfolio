import { searchActivities } from "@/adapters";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { localizeActivityTypeName } from "@/lib/activity-utils";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { cn } from "@/lib/utils";
import { useQuery } from "@tanstack/react-query";
import { Badge, Button, Icons, QuantityDisplay, Spinner, useDateFormatting } from "@wealthfolio/ui";
import { AmountDisplay } from "@wealthfolio/ui/components/financial/amount-display";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useResolveAmbiguousRelinkActivity } from "../hooks/use-broker-relink";
import { getRelinkDuplicateInfo } from "../lib/relink-duplicate";
import type { AmbiguousRelinkActivityResolution } from "../types";

interface RelinkActivityLike {
  id?: string | null;
  status?: string | null;
  needsReview?: boolean | null;
  metadata?: Record<string, unknown> | string | null;
  activityType?: string | null;
  assetSymbol?: string | null;
  date?: Date | string | null;
  activityDate?: Date | string | null;
  amount?: string | number | null;
  quantity?: string | number | null;
  fee?: string | number | null;
  currency?: string | null;
  comment?: string | null;
  notes?: string | null;
  description?: string | null;
}

interface RelinkDuplicateResolutionPanelProps {
  activity: RelinkActivityLike | null | undefined;
  onResolved?: () => void;
}

function reasonTranslationKey(reason: string | null): string {
  switch (reason) {
    case "external_reference_changed_details":
      return "connect:relink.duplicate.reasonExternalReference";
    case "shifted_date_or_fee":
      return "connect:relink.duplicate.reasonShiftedDateOrFee";
    default:
      return "connect:relink.duplicate.reasonGeneric";
  }
}

function normalizedDay(rawDate: Date | string | null | undefined): string | null {
  if (!rawDate) return null;
  const date = typeof rawDate === "string" ? new Date(rawDate) : rawDate;
  if (Number.isNaN(date.getTime())) return null;
  return date.toISOString().slice(0, 10);
}

function normalizedNumber(value: string | number | null | undefined): number | null {
  if (value === null || value === undefined || String(value).trim() === "") return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function CompactActivitySummary({
  label,
  tone,
  activity,
  otherActivity,
  isHidden,
}: {
  label: string;
  tone: "incoming" | "existing";
  activity: RelinkActivityLike;
  otherActivity?: RelinkActivityLike | null;
  isHidden: boolean;
}) {
  const { t } = useTranslation();
  const dateFormatting = useDateFormatting();
  const rawDate = activity.date ?? activity.activityDate;
  const dateValue = rawDate
    ? dateFormatting.formatDate(typeof rawDate === "string" ? new Date(rawDate) : rawDate)
    : "-";
  const amountNum = normalizedNumber(activity.amount);
  const otherAmountNum = otherActivity ? normalizedNumber(otherActivity.amount) : null;
  const feeNum = normalizedNumber(activity.fee);
  const otherFeeNum = otherActivity ? normalizedNumber(otherActivity.fee) : null;
  const quantityNum = normalizedNumber(activity.quantity);

  const dateDiffers =
    Boolean(otherActivity) &&
    normalizedDay(rawDate) !== normalizedDay(otherActivity?.date ?? otherActivity?.activityDate);
  const amountDiffers =
    Boolean(otherActivity) &&
    amountNum !== null &&
    otherAmountNum !== null &&
    amountNum !== otherAmountNum;
  const feeDiffers = Boolean(otherActivity) && (feeNum ?? 0) !== (otherFeeNum ?? 0);

  return (
    <div className="bg-background space-y-2 rounded-lg border p-3 text-xs">
      <div className="flex items-center justify-between gap-2">
        <Badge
          variant={tone === "incoming" ? "outline" : "secondary"}
          className="text-2xs h-5 font-medium"
        >
          {label}
        </Badge>
        <span
          dir="ltr"
          className={cn(
            "tabular-nums",
            dateDiffers ? "text-warning-subtle-foreground font-medium" : "text-muted-foreground",
          )}
        >
          {dateValue}
        </span>
      </div>

      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <span className="text-foreground text-sm font-medium">
          {activity.activityType ? localizeActivityTypeName(t, activity.activityType) : "-"}
          {activity.assetSymbol ? ` · ${activity.assetSymbol}` : ""}
        </span>
        <span
          className={cn(
            "text-sm font-semibold tabular-nums",
            amountDiffers && "text-warning-subtle-foreground",
          )}
        >
          {amountNum !== null && activity.currency ? (
            <AmountDisplay value={amountNum} currency={activity.currency} isHidden={isHidden} />
          ) : (
            "-"
          )}
        </span>
      </div>

      {(quantityNum !== null && quantityNum !== 0) || (feeNum !== null && feeNum !== 0) ? (
        <div className="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-1">
          {quantityNum !== null && quantityNum !== 0 && (
            <span>
              {t("activity:activity_quantity")}:{" "}
              <QuantityDisplay value={quantityNum} isHidden={isHidden} />
            </span>
          )}
          {feeNum !== null && feeNum !== 0 && activity.currency && (
            <span className={cn(feeDiffers && "text-warning-subtle-foreground font-medium")}>
              {t("activity:field_fee")}:{" "}
              <AmountDisplay value={feeNum} currency={activity.currency} isHidden={isHidden} />
            </span>
          )}
        </div>
      ) : null}

      {(activity.comment || activity.notes || activity.description) && (
        <p dir="auto" className="text-muted-foreground truncate rtl:text-right">
          {activity.comment || activity.notes || activity.description}
        </p>
      )}
    </div>
  );
}

/**
 * Shown whenever a user opens a staged `DRAFT` activity flagged as a possible
 * duplicate during broker account relinking. Lets the user explicitly choose
 * between removing the duplicate or keeping both transactions.
 */
export function RelinkDuplicateResolutionPanel({
  activity,
  onResolved,
}: RelinkDuplicateResolutionPanelProps) {
  const info = getRelinkDuplicateInfo(
    activity
      ? {
          status: activity.status,
          needsReview: activity.needsReview,
          metadata: activity.metadata,
        }
      : null,
  );
  const activityId = activity?.id;

  if (!info || !activityId || !activity) return null;

  return (
    <RelinkDuplicateResolutionPanelContent
      activity={activity}
      activityId={activityId}
      candidateId={info.candidateActivityId}
      reason={info.reason}
      onResolved={onResolved}
    />
  );
}

function RelinkDuplicateResolutionPanelContent({
  activity,
  activityId,
  candidateId,
  reason,
  onResolved,
}: {
  activity: RelinkActivityLike;
  activityId: string;
  candidateId: string;
  reason: string | null;
  onResolved?: () => void;
}) {
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const resolveMutation = useResolveAmbiguousRelinkActivity();
  const [pendingAction, setPendingAction] = useState<AmbiguousRelinkActivityResolution | null>(
    null,
  );

  const candidateQuery = useQuery({
    queryKey: [QueryKeys.ACTIVITIES, "relink-candidate", candidateId],
    queryFn: async () => {
      const result = await searchActivities(0, 1, { activityIds: [candidateId] }, "");
      return result.data[0] ?? null;
    },
    enabled: Boolean(candidateId),
    staleTime: 30_000,
  });

  const handleResolve = async (resolution: AmbiguousRelinkActivityResolution) => {
    setPendingAction(resolution);
    try {
      await resolveMutation.mutateAsync({ activityId, resolution });
      toast.success(
        resolution === "discard_duplicate"
          ? t("connect:relink.duplicate.discardedToast")
          : t("connect:relink.duplicate.keptBothToast"),
      );
      onResolved?.();
    } catch (error) {
      const normalized = backendError(error);
      const message =
        normalized && normalized.errorCode !== "internal_error"
          ? backendErrorText(normalized, t)
          : error instanceof Error
            ? error.message
            : t("connect:errors.unknown");
      toast.error(t("connect:relink.duplicate.resolveFailed"), { description: message });
    } finally {
      setPendingAction(null);
    }
  };

  const isBusy = resolveMutation.isPending;

  return (
    <section
      role="status"
      aria-label={t("connect:relink.duplicate.title")}
      className="border-warning/35 bg-warning-subtle/25 space-y-3 rounded-xl border p-3.5 sm:p-4"
      data-testid="relink-duplicate-resolution-panel"
    >
      <div className="flex items-start gap-2.5">
        <div className="bg-warning-subtle text-warning-subtle-foreground mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-full">
          <Icons.AlertTriangle className="size-3.5" aria-hidden="true" />
        </div>
        <div className="min-w-0 flex-1">
          <h4 className="text-foreground text-sm font-semibold">
            {t("connect:relink.duplicate.title")}
          </h4>
          <p className="text-muted-foreground mt-0.5 text-xs leading-relaxed">
            {t(reasonTranslationKey(reason))}
          </p>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <CompactActivitySummary
          label={t("connect:relink.duplicate.incomingLabel")}
          tone="incoming"
          activity={activity}
          otherActivity={candidateQuery.data}
          isHidden={isBalanceHidden}
        />
        {candidateQuery.isLoading ? (
          <div className="bg-background text-muted-foreground flex items-center justify-center rounded-lg border p-3 text-xs">
            <Spinner className="me-1.5 size-3.5" />
            {t("common:loading")}
          </div>
        ) : candidateQuery.data ? (
          <CompactActivitySummary
            label={t("connect:relink.duplicate.existingLabel")}
            tone="existing"
            activity={candidateQuery.data}
            otherActivity={activity}
            isHidden={isBalanceHidden}
          />
        ) : (
          <div className="bg-background text-muted-foreground flex items-center rounded-lg border p-3 text-xs">
            {t("connect:relink.duplicate.existingUnavailable")}
          </div>
        )}
      </div>

      <div className="space-y-2">
        <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
          <Button
            type="button"
            size="sm"
            variant="default"
            className="min-h-10 w-full sm:min-h-9 sm:w-auto"
            disabled={isBusy}
            onClick={() => void handleResolve("discard_duplicate")}
          >
            {pendingAction === "discard_duplicate" ? (
              <Spinner className="me-1.5 size-3.5" />
            ) : (
              <Icons.Check className="me-1.5 size-3.5" />
            )}
            {t("connect:relink.duplicate.discardDuplicate")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="min-h-10 w-full sm:min-h-9 sm:w-auto"
            disabled={isBusy}
            onClick={() => void handleResolve("keep_both")}
          >
            {pendingAction === "keep_both" ? (
              <Spinner className="me-1.5 size-3.5" />
            ) : (
              <Icons.Copy className="me-1.5 size-3.5" />
            )}
            {t("connect:relink.duplicate.keepBoth")}
          </Button>
        </div>
        <p className="text-muted-foreground text-xs leading-relaxed">
          {t("connect:relink.duplicate.actionHint")}
        </p>
      </div>
    </section>
  );
}
