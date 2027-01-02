import { searchActivities } from "@/adapters";
import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { QueryKeys } from "@/lib/query-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isRelinkDuplicateActivity } from "../lib/relink-duplicate";
import {
  listBrokerRelinkCandidates,
  previewBrokerRelink,
  resolveAmbiguousRelinkActivity,
} from "../services/broker-service";
import type {
  BrokerRelinkPreview,
  PendingBrokerRelink,
  PreviewBrokerRelinkRequest,
  ResolveAmbiguousRelinkActivityRequest,
} from "../types";

const DUPLICATE_PAGE_SIZE = 500;

export function useBrokerRelinkCandidates(options?: { enabled?: boolean }) {
  return useQuery<PendingBrokerRelink[], Error>({
    queryKey: [QueryKeys.BROKER_RELINK_CANDIDATES],
    queryFn: listBrokerRelinkCandidates,
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
  });
}

export function usePreviewBrokerRelink() {
  return useMutation<BrokerRelinkPreview, Error, PreviewBrokerRelinkRequest>({
    mutationFn: (request) => previewBrokerRelink(request),
  });
}

/**
 * Counts unresolved staged possible-duplicate activities per local account ID.
 * Reads directly from stored DRAFT activities rather than the last import run's
 * warnings so subsequent successful syncs cannot hide unresolved duplicates.
 */
export async function fetchUnresolvedRelinkDuplicateCounts(): Promise<Record<string, number>> {
  const counts: Record<string, number> = {};
  let page = 0;
  let fetched = 0;

  while (true) {
    const response = await searchActivities(page, DUPLICATE_PAGE_SIZE, { needsReview: true }, "");
    for (const row of response.data) {
      if (!isRelinkDuplicateActivity(row)) continue;
      counts[row.accountId] = (counts[row.accountId] ?? 0) + 1;
    }
    fetched += response.data.length;
    const total = response.meta?.totalRowCount ?? fetched;
    if (response.data.length === 0 || fetched >= total) {
      break;
    }
    page += 1;
  }

  return counts;
}

export function useUnresolvedRelinkDuplicateCounts(options?: { enabled?: boolean }) {
  return useQuery<Record<string, number>, Error>({
    queryKey: [QueryKeys.ACTIVITIES, "relink-duplicate-counts"],
    queryFn: fetchUnresolvedRelinkDuplicateCounts,
    enabled: options?.enabled ?? true,
    staleTime: 30_000,
  });
}

export function useResolveAmbiguousRelinkActivity() {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: (request: ResolveAmbiguousRelinkActivityRequest) =>
      resolveAmbiguousRelinkActivity(request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      invalidateSpendingCaches(queryClient);
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_SYNC_STATES] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_RUNS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.PORTFOLIO_SUMMARY] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS_SUMMARY] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.NET_WORTH] });
    },
  });
}
