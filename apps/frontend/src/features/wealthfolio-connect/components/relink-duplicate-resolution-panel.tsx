import { searchActivities } from "@/adapters";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { localizeActivityTypeName } from "@/lib/activity-utils";
import { backendError, backendErrorText } from "@/lib/backend-error";
import { QueryKeys } from "@/lib/query-keys";
import { useQuery } from "@tanstack/react-query";
import {
  Alert,
  AlertDescription,
  AlertTitle,
  Button,
  Icons,
  QuantityDisplay,
  Spinner,
  useDateFormatting,
} from "@wealthfolio/ui";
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

function CompactActivitySummary({
  label,
  activity,
  isHidden,
}: {
  label: string;
  activity: RelinkActivityLike;
  isHidden: boolean;
}) {
  const { t } = useTranslation();
  const dateFormatting = useDateFormatting();
  const rawDate = activity.date ?? activity.activityDate;
  const dateValue = rawDate
    ? dateFormatting.formatDate(typeof rawDate === "string" ? new Date(rawDate) : rawDate)
    : "-";
  const hasAmount =
    activity.amount !== null &&
    activity.amount !== undefined &&
    String(activity.amount).trim() !== "";
  const hasQuantity =
    activity.quantity !== null &&
    activity.quantity !== undefined &&
    Number(activity.quantity) !== 0;
  const hasFee = activity.fee !== null && activity.fee !== undefined && Number(activity.fee) !== 0;

  return (
    <div className="bg-background/80 space-y-1.5 rounded-md border p-2.5 text-xs">
      <div className="text-muted-foreground font-medium">{label}</div>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <span className="font-medium">
          {activity.activityType ? localizeActivityTypeName(t, activity.activityType) : "-"}
          {activity.assetSymbol ? ` · ${activity.assetSymbol}` : ""}
        </span>
        <span className="font-semibold tabular-nums">
          {hasAmount && activity.currency ? (
            <AmountDisplay
              value={Number(activity.amount)}
              currency={activity.currency}
              isHidden={isHidden}
            />
          ) : (
            "-"
          )}
        </span>
      </div>
      <div className="text-muted-foreground flex flex-wrap items-center gap-x-3 gap-y-0.5">
        <span dir="ltr">{dateValue}</span>
        {hasQuantity && (
          <span>
            {t("activity:activity_quantity")}:{" "}
            <QuantityDisplay value={Number(activity.quantity)} isHidden={isHidden} />
          </span>
        )}
        {hasFee && activity.currency && (
          <span>
            {t("activity:field_fee")}:{" "}
            <AmountDisplay
              value={Number(activity.fee)}
              currency={activity.currency}
              isHidden={isHidden}
            />
          </span>
        )}
      </div>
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
 * between discarding the duplicate (binding the broker ID to the existing row)
 * or keeping both transactions.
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
    <Alert variant="warning" data-testid="relink-duplicate-resolution-panel">
      <Icons.AlertTriangle className="size-4" aria-hidden="true" />
      <AlertTitle className="text-sm font-semibold">
        {t("connect:relink.duplicate.title")}
      </AlertTitle>
      <AlertDescription className="text-xs leading-relaxed">
        {t(reasonTranslationKey(reason))}
      </AlertDescription>

      <div className="col-span-full mt-2 space-y-3">
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <CompactActivitySummary
            label={t("connect:relink.duplicate.incomingLabel")}
            activity={activity}
            isHidden={isBalanceHidden}
          />
          {candidateQuery.isLoading ? (
            <div className="bg-background/80 text-muted-foreground flex items-center justify-center rounded-md border p-3 text-xs">
              <Spinner className="me-1.5 size-3.5" />
              {t("common:loading")}
            </div>
          ) : candidateQuery.data ? (
            <CompactActivitySummary
              label={t("connect:relink.duplicate.existingLabel")}
              activity={candidateQuery.data}
              isHidden={isBalanceHidden}
            />
          ) : (
            <div className="bg-background/80 text-muted-foreground flex items-center rounded-md border p-3 text-xs">
              {t("connect:relink.duplicate.existingUnavailable")}
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            size="sm"
            variant="default"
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
    </Alert>
  );
}
