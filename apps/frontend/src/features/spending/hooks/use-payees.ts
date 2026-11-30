import i18n from "i18next";
import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { QueryKeys } from "@/lib/query-keys";

import {
  createPayee,
  listPayees,
  resumeActivityPayees,
  setActivityPayees,
} from "../adapters/payees";
import { invalidateSpendingCaches } from "../lib/invalidation";
import { indexPayees, resolvePayeeId } from "../lib/payee";
import type { Payee, PayeeSummary, PayeeValue } from "../types/payee";

export function usePayees() {
  return useQuery<Payee[], Error>({
    queryKey: [QueryKeys.SPENDING_PAYEES],
    queryFn: listPayees,
  });
}

/** The payee of each stored reference; undefined until the payees load. */
export function usePayeeIndex(): Map<string, Payee> | undefined {
  const { data } = usePayees();
  return useMemo(() => data && indexPayees(data), [data]);
}

/** Creates the payee with a name, or returns the one that already has it. */
export function useCreatePayee() {
  const queryClient = useQueryClient();
  return useMutation<PayeeSummary, Error, string>({
    mutationFn: (name) => createPayee({ name }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: [QueryKeys.SPENDING_PAYEES] }),
  });
}

/**
 * Sets the payee of transactions by hand, creating the payee of a new name
 * first; null clears it by hand.
 */
export function useSetActivityPayees() {
  const queryClient = useQueryClient();
  return useMutation<void, Error, { activityIds: string[]; payee: PayeeValue | null }>({
    mutationFn: async ({ activityIds, payee }) => {
      const payeeId = await resolvePayeeId(payee, (name) => createPayee({ name }));
      await setActivityPayees(activityIds, payeeId);
    },
    onError: () => toast.error(i18n.t("spending:payees.setFailed")),
    // Also after a failure: the payee may have been created.
    onSettled: () => invalidateSpendingCaches(queryClient),
  });
}

/** Finds the payees of transactions again instead of the user's choice. */
export function useResumeActivityPayees() {
  const queryClient = useQueryClient();
  return useMutation<void, Error, string[]>({
    mutationFn: resumeActivityPayees,
    onError: () => toast.error(i18n.t("spending:payees.setFailed")),
    onSettled: () => invalidateSpendingCaches(queryClient),
  });
}
