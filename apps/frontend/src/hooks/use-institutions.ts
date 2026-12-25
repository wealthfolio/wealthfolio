import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";

import {
  createInstitution,
  deleteInstitution,
  getInstitutions,
  renameInstitution,
} from "@/adapters";
import { institutionName } from "@/lib/institution";
import { QueryKeys } from "@/lib/query-keys";

export function useInstitutions({ enabled = true }: { enabled?: boolean } = {}) {
  return useQuery({ queryKey: [QueryKeys.PLATFORMS], queryFn: getInstitutions, enabled });
}

/** Institutions' names by id, for a list that groups accounts by institution. */
export function useInstitutionNames(enabled: boolean) {
  const { data, isLoading } = useInstitutions({ enabled });
  const names = useMemo(
    () => new Map(data?.map((institution) => [institution.id, institutionName(institution)])),
    [data],
  );
  // A disabled query still reports loading while something else reads the list.
  return { names, isLoading: enabled && isLoading };
}

/** The logos Connect gives its brokers, by institution id. They are remote images. */
export function useBrokerLogos({ enabled = true }: { enabled?: boolean } = {}) {
  const { data } = useInstitutions({ enabled });
  return useMemo(
    () => new Map(data?.map((institution) => [institution.id, institution.logoUrl ?? undefined])),
    [data],
  );
}

/** Adds, renames and deletes the user's own institutions. The caller reports errors. */
export function useInstitutionMutations() {
  const queryClient = useQueryClient();
  const refreshInstitutions = () =>
    queryClient.invalidateQueries({ queryKey: [QueryKeys.PLATFORMS] });

  const create = useMutation({ mutationFn: createInstitution, onSuccess: refreshInstitutions });
  const rename = useMutation({
    mutationFn: ({ id, name }: { id: string; name: string }) => renameInstitution(id, name),
    onSuccess: refreshInstitutions,
  });
  const remove = useMutation({
    mutationFn: deleteInstitution,
    // Its accounts lost their link, and its logo was deleted with it.
    onSuccess: () =>
      Promise.all([
        refreshInstitutions(),
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS] }),
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ENTITY_IMAGE_INDEX] }),
      ]),
  });
  return { create, rename, remove };
}
