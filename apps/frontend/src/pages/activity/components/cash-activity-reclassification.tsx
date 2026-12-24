import { updateActivity } from "@/adapters";
import {
  isActivityEditCancelled,
  useActivitySplitReview,
} from "@/features/spending/components/activity-split-review-provider";
import { getCashActivityLabel, isCreditCardAccountType } from "@/features/spending/lib/constants";
import { isCashSymbol } from "@/lib/activity-utils";
import type { ActivityUpdate } from "@/lib/types";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Alert,
  AlertDescription,
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
} from "@wealthfolio/ui";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { mapActivityTypeToPicker } from "../utils";

interface CashReclassificationActivity {
  id?: string;
  accountId?: string;
  activityType?: string;
  activityTypeOverride?: string;
  assetId?: string;
  assetSymbol?: string | null;
  sourceGroupId?: string;
  counterpartActivityId?: string;
  currency?: string;
  date?: string;
  activityDate?: string;
  comment?: string;
  notes?: string;
}

interface CashActivityReclassificationProps {
  activity?: CashReclassificationActivity;
  /** The activity's account type; a credit card has its own counterparts. */
  accountType?: string;
  onSuccess?: () => void;
  disabled?: boolean;
  /** The sheet offers "Change type", which unlinks a linked leg as it saves. */
  canChangeType?: boolean;
}

const RECLASSIFICATION_TYPES: Record<string, string> = {
  WITHDRAWAL: "TRANSFER_OUT",
  TRANSFER_OUT: "WITHDRAWAL",
  DEPOSIT: "TRANSFER_IN",
  TRANSFER_IN: "DEPOSIT",
};

// A card holds no deposits: its payment comes back from, and returns to, a refund/credit.
const CARD_RECLASSIFICATION_TYPES: Record<string, string> = {
  ...RECLASSIFICATION_TYPES,
  CREDIT: "TRANSFER_IN",
  TRANSFER_IN: "CREDIT",
};

type SavedCashActivity = CashReclassificationActivity & { id: string; accountId: string };

/** The transfer a saved cash row can become, or the cash type a transfer can, by its type alone. */
function getReclassification(
  activity: CashReclassificationActivity | undefined,
  accountType: string | undefined,
): { activity: SavedCashActivity; target: string } | null {
  const isCard = isCreditCardAccountType(accountType);
  const type = activity?.activityTypeOverride?.trim() || activity?.activityType || "";
  const target = (isCard ? CARD_RECLASSIFICATION_TYPES : RECLASSIFICATION_TYPES)[type];
  const asset = activity?.assetId || activity?.assetSymbol;
  if (
    !target ||
    !activity?.id ||
    !activity.accountId ||
    !(activity.date || activity.activityDate) ||
    (asset && !isCashSymbol(asset))
  ) {
    return null;
  }
  return { activity: { ...activity, id: activity.id, accountId: activity.accountId }, target };
}

/**
 * The stored type a phone's type list saves for `pickedType` by changing the type alone, which
 * keeps the fee and the exact amount. Undefined where the picked type's form has to save it, as
 * for a linked leg, which that form unlinks.
 */
export function getTypeOnlyChange(
  activity: CashReclassificationActivity | undefined,
  accountType: string | undefined,
  pickedType: string,
): string | undefined {
  const target = getReclassification(activity, accountType)?.target;
  if (!target || (activity?.sourceGroupId && !target.startsWith("TRANSFER"))) return undefined;
  return mapActivityTypeToPicker(target) === pickedType ? target : undefined;
}

/** Reclassifies a saved row separately from unsaved edits, without rounding its values. */
export function CashActivityReclassification(props: CashActivityReclassificationProps) {
  const reclassification = getReclassification(props.activity, props.accountType);
  if (!reclassification) return null;
  const { activity, target } = reclassification;
  // A linked leg only gets advice to unlink first. "Change type" in the same
  // sheet unlinks and retypes in one save, so where it is offered, show nothing.
  const linkedLeg =
    !!activity.sourceGroupId && !!activity.counterpartActivityId && !target.startsWith("TRANSFER");
  if (linkedLeg && props.canChangeType) {
    return null;
  }
  return <ReclassificationAction {...props} activity={activity} target={target} />;
}

function ReclassificationAction({
  activity,
  target,
  accountType,
  onSuccess,
  disabled,
}: CashActivityReclassificationProps & {
  activity: SavedCashActivity;
  target: string;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const label = t("activity:cash_reclassification.action", {
    type: isCreditCardAccountType(accountType)
      ? getCashActivityLabel(t, target, accountType)
      : t(`activity:type_${target.toLowerCase()}`),
  });

  return (
    <div className="space-y-2">
      {activity.sourceGroupId &&
      activity.counterpartActivityId &&
      !target.startsWith("TRANSFER") ? (
        <p className="text-muted-foreground text-sm">
          {t("activity:cash_reclassification.linked")}
        </p>
      ) : (
        <Button type="button" variant="outline" disabled={disabled} onClick={() => setOpen(true)}>
          {label}
        </Button>
      )}
      <CashReclassificationDialog
        activity={activity}
        target={target}
        title={label}
        open={open}
        onOpenChange={setOpen}
        onSuccess={onSuccess}
      />
    </div>
  );
}

/** Confirms and saves a change of the type alone. */
export function CashReclassificationDialog({
  activity,
  target,
  title,
  open,
  onOpenChange,
  onSuccess,
}: {
  activity: CashReclassificationActivity;
  target: string;
  title: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSuccess?: () => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const reviewEdits = useActivitySplitReview();
  const mutation = useMutation({
    mutationFn: async () => {
      const update: ActivityUpdate = {
        id: activity.id!,
        accountId: activity.accountId!,
        activityType: target,
        activityDate: activity.activityDate ?? activity.date!,
        currency: activity.currency,
        comment: activity.comment ?? activity.notes ?? null,
        ...(target.startsWith("TRANSFER") && { metadata: { flow: { is_external: true } } }),
      };
      const [reviewed] = await reviewEdits([update]);
      return updateActivity(reviewed);
    },
    onSuccess: () => {
      queryClient.invalidateQueries();
      onOpenChange(false);
      onSuccess?.();
    },
  });
  const error = mutation.error && !isActivityEditCancelled(mutation.error);

  return (
    <AlertDialog
      open={open}
      onOpenChange={(isOpen) => {
        if (!isOpen) mutation.reset();
        onOpenChange(isOpen);
      }}
    >
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription>
            {t("activity:cash_reclassification.description")}{" "}
            {target.startsWith("TRANSFER") && t("activity:cash_reclassification.external")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {error && (
          <Alert variant="destructive">
            <AlertDescription>{String(mutation.error)}</AlertDescription>
          </Alert>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={mutation.isPending}>{t("common:cancel")}</AlertDialogCancel>
          <Button type="button" disabled={mutation.isPending} onClick={() => mutation.mutate()}>
            {t("common:save")}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
