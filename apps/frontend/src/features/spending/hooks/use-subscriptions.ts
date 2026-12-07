import i18n from "i18next";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { QueryKeys } from "@/lib/query-keys";

import {
  decideSubscription,
  getSubscriptions,
  mergeSubscriptionDuplicates,
  updateSubscription,
} from "../adapters/subscriptions";
import type {
  NewSubscription,
  Subscription,
  SubscriptionsOverview,
  UpdateSubscription,
} from "../types/subscription";

export function useSubscriptions(enabled = true) {
  return useQuery<SubscriptionsOverview, Error>({
    queryKey: [QueryKeys.SPENDING_SUBSCRIPTIONS],
    queryFn: getSubscriptions,
    enabled,
  });
}

export function useSubscriptionMutations() {
  const queryClient = useQueryClient();
  const options = {
    onError: () => toast.error(i18n.t("spending:payees.saveFailed")),
    // Also after a failure, as it can mean that the list is out of date. Until
    // the list is read again, the change is pending.
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: [QueryKeys.SPENDING_SUBSCRIPTIONS] }),
  };
  const decide = useMutation<Subscription, Error, NewSubscription>({
    mutationFn: decideSubscription,
    ...options,
  });
  const update = useMutation<Subscription, Error, { id: string; patch: UpdateSubscription }>({
    mutationFn: ({ id, patch }) => updateSubscription(id, patch),
    ...options,
  });
  const merge = useMutation<string, Error, string>({
    mutationFn: mergeSubscriptionDuplicates,
    ...options,
  });
  return { decide, update, merge };
}
