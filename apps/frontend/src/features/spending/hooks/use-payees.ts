import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { QueryKeys } from "@/lib/query-keys";

import { createPayee, listPayees } from "../adapters/payees";
import { indexPayees } from "../lib/payee";
import type { Payee, PayeeSummary } from "../types/payee";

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
