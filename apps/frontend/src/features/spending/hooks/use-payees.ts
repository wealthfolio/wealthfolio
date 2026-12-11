import i18n from "i18next";
import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { QueryKeys } from "@/lib/query-keys";

import {
  createPayee,
  deletePayee,
  getLookalikePayees,
  getPayeeMatching,
  getPayeeSuggestions,
  getPayeeUsage,
  listPayeeBrands,
  listPayees,
  mergePayee,
  restoreActivityPayees,
  resumeActivityPayees,
  setActivityPayees,
  updatePayee,
} from "../adapters/payees";
import { invalidateSpendingCaches } from "../lib/invalidation";
import { indexPayees, resolvePayeeId } from "../lib/payee";
import type {
  ClearedPayee,
  NewPayee,
  Payee,
  PayeeBrand,
  PayeeMatching,
  PayeeSuggestion,
  PayeeSummary,
  PayeeUsage,
  PayeeValue,
  UpdatePayee,
} from "../types/payee";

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

/** What each payee's transactions add up to, by payee. */
export function usePayeeUsage() {
  return useQuery<PayeeUsage[], Error, Map<string, PayeeUsage>>({
    // Under the payees' key, so what refreshes them refreshes this too.
    queryKey: [QueryKeys.SPENDING_PAYEES, "usage"],
    queryFn: getPayeeUsage,
    select: usageByPayee,
  });
}

const usageByPayee = (usage: PayeeUsage[]) => new Map(usage.map((row) => [row.payeeId, row]));

/** Groups of payees that look like one, by ID. */
export function useLookalikePayees() {
  return useQuery<string[][], Error>({
    // Under the payees' key, so what changes payees refreshes this too.
    queryKey: [QueryKeys.SPENDING_PAYEES, "lookalikes"],
    queryFn: getLookalikePayees,
  });
}

/** The bank texts that find a payee for new transactions. */
export function usePayeeMatching(payeeId: string) {
  return useQuery<PayeeMatching, Error>({
    // Under the payees' key, so what changes payees refreshes this too.
    queryKey: [QueryKeys.SPENDING_PAYEES, "matching", payeeId],
    queryFn: () => getPayeeMatching(payeeId),
  });
}

/** The payees proposed for transactions without one, by money. */
export function usePayeeSuggestions(enabled = true) {
  return useQuery<PayeeSuggestion[], Error>({
    // Under the payees' key, so what changes payees refreshes this too.
    queryKey: [QueryKeys.SPENDING_PAYEES, "suggestions"],
    queryFn: getPayeeSuggestions,
    enabled,
  });
}

/** The brands a payee can be given. They change only with the app. */
export function usePayeeBrands() {
  return useQuery<PayeeBrand[], Error>({
    queryKey: [QueryKeys.SPENDING_PAYEE_BRANDS],
    queryFn: listPayeeBrands,
    staleTime: Infinity,
  });
}

export function usePayeeMutations() {
  const queryClient = useQueryClient();
  const onSettled = () => invalidateSpendingCaches(queryClient);
  const onError = () => toast.error(i18n.t("spending:payees.saveFailed"));
  const create = useMutation<PayeeSummary, Error, NewPayee>({
    mutationFn: createPayee,
    onError,
    onSettled,
  });
  const update = useMutation<PayeeSummary, Error, { id: string; patch: UpdatePayee }>({
    mutationFn: ({ id, patch }) => updatePayee(id, patch),
    onError,
    onSettled,
  });
  const merge = useMutation<void, Error, { id: string; targetId: string }>({
    mutationFn: ({ id, targetId }) => mergePayee(id, targetId),
    onError,
    onSettled,
  });
  const remove = useMutation<void, Error, string>({
    mutationFn: deletePayee,
    onError,
    onSettled,
    // The payees' logos were deleted with them.
    onSuccess: () => queryClient.invalidateQueries({ queryKey: [QueryKeys.ENTITY_IMAGE_INDEX] }),
  });
  return { create, update, merge, remove };
}

/** Creates the payee with a name, or returns the one that already has it. */
export function useCreatePayee() {
  const queryClient = useQueryClient();
  return useMutation<PayeeSummary, Error, string>({
    mutationFn: (name) => createPayee({ name }),
    onError: () => toast.error(i18n.t("spending:payees.saveFailed")),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: [QueryKeys.SPENDING_PAYEES] }),
  });
}

interface SetActivityPayees {
  activityIds: string[];
  payee: PayeeValue | null;
  /** False leaves categories alone, as when a payee is put back. */
  categorize?: boolean;
}

/**
 * Sets the payee of transactions by hand, creating the payee of a new name
 * first; null clears it by hand.
 */
export function useSetActivityPayees() {
  const queryClient = useQueryClient();
  return useMutation<void, Error, SetActivityPayees>({
    mutationFn: async ({ activityIds, payee, categorize = true }) => {
      const payeeId = await resolvePayeeId(payee, (name) => createPayee({ name }));
      await (categorize
        ? setActivityPayees(activityIds, payeeId)
        : setActivityPayees(activityIds, payeeId, false));
    },
    onError: () => toast.error(i18n.t("spending:payees.setFailed")),
    // Also after a failure: the payee may have been created.
    onSettled: () => invalidateSpendingCaches(queryClient),
  });
}

/**
 * Puts back the payees the user cleared, each with the source it had. A row
 * given a payee since keeps it.
 */
export function useRestoreClearedPayees() {
  const queryClient = useQueryClient();
  return useMutation<number, Error, ClearedPayee[]>({
    mutationFn: restoreActivityPayees,
    onSuccess: (restored) => {
      if (restored > 0) toast.success(i18n.t("spending:payees.setCount", { count: restored }));
    },
    onError: () => toast.error(i18n.t("spending:payees.setFailed")),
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
