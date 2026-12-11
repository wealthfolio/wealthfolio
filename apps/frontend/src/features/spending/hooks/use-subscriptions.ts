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
import { payeeUndoToast } from "../lib/payee";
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

interface UpdateVariables {
  id: string;
  patch: UpdateSubscription;
  /** What to say once it is saved, and the values Undo puts back. */
  undo?: { message: string; patch: UpdateSubscription };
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
  // Outside the mutation, as the sheet that saved is closed by then.
  const revert = async (id: string, patch: UpdateSubscription) => {
    try {
      await updateSubscription(id, patch);
      toast.success(i18n.t("spending:subscriptions.undone"));
    } catch {
      options.onError();
    } finally {
      void options.onSettled();
    }
  };
  const update = useMutation<Subscription, Error, UpdateVariables>({
    mutationFn: ({ id, patch }) => updateSubscription(id, patch),
    ...options,
    onSuccess: (_, { id, undo }) => {
      if (!undo) return;
      toast.success(
        undo.message,
        payeeUndoToast(i18n.t, () => void revert(id, undo.patch)),
      );
    },
  });
  const merge = useMutation<string, Error, string>({
    mutationFn: mergeSubscriptionDuplicates,
    ...options,
  });
  return { decide, update, merge };
}
