import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ActivityStatus } from "@/lib/constants";
import type { ActivityBulkMutationRequest, ActivityDetails } from "@/lib/types";

import { hasFinalCashAmountForApproval } from "../components/activity-data-grid/activity-utils";
import { useActivityMutations } from "./use-activity-mutations";

/** The rows picked in the phone list, and what can be done with all of them. */
export function useActivitySelection(activities: ActivityDetails[]) {
  const { t } = useTranslation();
  const { saveActivitiesMutation } = useActivityMutations();
  const [active, setActive] = useState(false);
  const [ids, setIds] = useState<ReadonlySet<string>>(new Set());

  // Only rows the list shows count, so a filter never leaves hidden ones selected.
  const selected = activities.filter((activity) => ids.has(activity.id));
  const allSelected = activities.length > 0 && selected.length === activities.length;
  const toReview = selected.filter((activity) => activity.needsReview);

  /** The server saves every row or none, and the mutation says why it refused. */
  const save = async (request: ActivityBulkMutationRequest) => {
    try {
      const result = await saveActivitiesMutation.mutateAsync(request);
      return result.errors.length === 0 ? result : null;
    } catch {
      return null;
    }
  };

  return {
    active,
    selected,
    allSelected,
    toReview,
    isSaving: saveActivitiesMutation.isPending,
    /** Starts selecting, with a row already picked when it began from one. */
    start: (id?: string) => {
      setActive(true);
      setIds(new Set(id ? [id] : []));
    },
    stop: () => {
      setActive(false);
      setIds(new Set());
    },
    toggle: (id: string) =>
      setIds((prev) => {
        const next = new Set(prev);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    toggleAll: () => setIds(new Set(allSelected ? [] : activities.map((activity) => activity.id))),
    approve: async () => {
      // As in the edit grid, a row without its amount stays in review rather
      // than failing the rows approved with it.
      const approvable = toReview.filter(hasFinalCashAmountForApproval);
      const incomplete = toReview.length - approvable.length;
      if (incomplete > 0)
        toast.error(t("activity:datagrid.approve_missing_amount", { count: incomplete }), {
          description: t("activity:datagrid.approve_missing_amount_description"),
        });
      if (approvable.length === 0) return;
      // Fields left out keep what is stored; the server asks for the asset again.
      const saved = await save({
        updates: approvable.map((activity) => ({
          id: activity.id,
          accountId: activity.accountId,
          activityType: activity.activityType,
          activityDate: activity.date,
          currency: activity.currency,
          ...(activity.assetId ? { asset: { id: activity.assetId } } : {}),
          needsReview: false,
          ...(activity.status === ActivityStatus.DRAFT ? { status: ActivityStatus.POSTED } : {}),
        })),
      });
      if (!saved) return;
      toast.success(t("activity:datagrid.approved_count", { count: approvable.length }));
      setIds(new Set());
    },
    /** Also deletes the other side of a linked transfer or conversion. */
    remove: async () => {
      const saved = await save({ deleteIds: selected.map((activity) => activity.id) });
      if (!saved) return;
      toast.success(t("spending:txTab.deletedCount", { count: saved.deleted.length }));
      setIds(new Set());
    },
  };
}
