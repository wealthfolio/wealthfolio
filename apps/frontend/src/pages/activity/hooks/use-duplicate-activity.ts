import { createActivity, saveActivities } from "@/adapters";
import type { Activity, ActivityCreate, ActivityDetails } from "@/lib/types";
import { useMutation } from "@tanstack/react-query";
import { buildConversionDuplicate } from "../utils/conversion-counterpart";
import { buildSameAccountFxDuplicate } from "../utils/duplicate-fx-transfer";

interface DuplicateActivityOptions<Source> {
  getActivityDetails: (source: Source) => ActivityDetails;
  buildSingleCopy: (source: Source) => ActivityCreate;
  duplicateConversions?: boolean;
  onSuccess: (activity: Activity) => void;
  onError: (error: Error) => void;
}

async function saveDuplicatePair(
  creates: ActivityCreate[],
  matchesSource: (copy: Activity) => boolean,
  failureMessage: string,
): Promise<Activity> {
  const result = await saveActivities({ creates });
  if (result.errors.length) {
    throw new Error(result.errors.map((error) => error.message).join("; "));
  }
  const duplicate = result.created.find(matchesSource);
  if (!duplicate || result.created.length !== 2) throw new Error(failureMessage);
  return duplicate;
}

/** Saves a duplicate immediately. Editable grid drafts use the copy helpers directly. */
export function useDuplicateActivity<Source>({
  getActivityDetails,
  buildSingleCopy,
  duplicateConversions,
  onSuccess,
  onError,
}: DuplicateActivityOptions<Source>) {
  return useMutation({
    mutationFn: async (source: Source) => {
      const activity = getActivityDetails(source);
      const conversion = duplicateConversions ? await buildConversionDuplicate(activity) : null;
      if (conversion) {
        return saveDuplicatePair(
          conversion,
          (copy) => copy.subtype === activity.subtype,
          "Failed duplicating conversion.",
        );
      }

      const exchange = await buildSameAccountFxDuplicate(activity);
      if (exchange) {
        return saveDuplicatePair(
          exchange,
          (leg) => leg.activityType === activity.activityType,
          "Failed duplicating transfer pair.",
        );
      }

      return createActivity(buildSingleCopy(source));
    },
    onSuccess,
    onError,
  });
}
