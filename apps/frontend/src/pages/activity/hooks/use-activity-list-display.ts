import { usePersistentState } from "@/hooks/use-persistent-state";
import type { ActivityDetails } from "@/lib/types";

/** What the phone's compact activity rows show beside the activity itself. */
export interface ActivityListDisplay {
  account: boolean;
  price: boolean;
}

/** The price starts off: with it, a row's line has little room left for the account. */
export const DEFAULT_ACTIVITY_LIST_DISPLAY: ActivityListDisplay = { account: true, price: false };

export function useActivityListDisplay() {
  return usePersistentState("activity-list-display", DEFAULT_ACTIVITY_LIST_DISPLAY);
}

/** An account is only worth its place in a row when the list covers several. */
export function spansAccounts(activities: ActivityDetails[]): boolean {
  return activities.some((activity) => activity.accountId !== activities[0].accountId);
}
