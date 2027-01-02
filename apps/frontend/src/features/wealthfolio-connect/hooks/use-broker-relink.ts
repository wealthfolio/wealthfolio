import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { QueryKeys } from "@/lib/query-keys";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  listBrokerRelinkCandidates,
  previewBrokerRelink,
  resolveAmbiguousRelinkActivity,
  resolveBrokerRelink,
} from "../services/broker-service";
import type {
  BrokerRelinkPreview,
  PendingBrokerRelink,
  PreviewBrokerRelinkRequest,
  ResolveAmbiguousRelinkActivityRequest,
  ResolveBrokerRelinkRequest,
  ResolveBrokerRelinkResponse,
} from "../types";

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

export function useResolveBrokerRelink() {
  const queryClient = useQueryClient();

  return useMutation<ResolveBrokerRelinkResponse, Error, ResolveBrokerRelinkRequest>({
    mutationFn: (request) => resolveBrokerRelink(request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_RELINK_CANDIDATES] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS_SUMMARY] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_ACCOUNTS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_CONNECTIONS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.BROKER_SYNC_STATES] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.IMPORT_RUNS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.SYNCED_ACCOUNTS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      invalidateSpendingCaches(queryClient);
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.HOLDINGS] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.PORTFOLIO_SUMMARY] });
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.NET_WORTH] });
    },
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
