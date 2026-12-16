import type { ActivityDetails } from "@/lib/types";
import { toDateKey } from "@/pages/account/cash-audit";

export function buildActivityFilterUrl(activity: ActivityDetails, timezone?: string): string {
  const params = new URLSearchParams();

  if (activity.accountId) {
    params.set("account", activity.accountId);
  }

  const dateKey = toDateKey(activity.date, timezone);
  if (dateKey) {
    params.set("from", dateKey);
    params.set("to", dateKey);
  }

  if (activity.activityType) {
    params.set("types", activity.activityType);
  }

  const searchTerm = getActivitySearchTerm(activity);
  if (searchTerm) {
    params.set("q", searchTerm);
  }

  const query = params.toString();
  return query ? `/activities?${query}` : "/activities";
}

function getActivitySearchTerm(activity: ActivityDetails): string | null {
  const candidates = [activity.assetSymbol, activity.assetName, activity.assetId];
  const value = candidates.find((candidate) => candidate?.trim());
  return value?.trim() ?? null;
}
