import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { useTranslation } from "react-i18next";

import { deleteEntityImage, listEntityImages, logger, setEntityImage } from "@/adapters";
import { entityImageDataUri, entityImageRegistry } from "@/lib/entity-image-registry";
import type { EntityImageSlot } from "@/lib/entity-image-registry";
import { QueryKeys } from "@/lib/query-keys";
import type { EntityImage, EntityImageSummary } from "@/lib/types";

const INDEX_KEY = [QueryKeys.ENTITY_IMAGE_INDEX] as const;

export function useEntityImageIndex() {
  return useQuery({
    queryKey: INDEX_KEY,
    queryFn: listEntityImages,
    staleTime: 24 * 60 * 60 * 1000,
    gcTime: Infinity,
    refetchOnWindowFocus: false,
    // A fresh array on every fetch so `EntityImageRegistrySync` re-applies the index after a reset.
    structuralSharing: false,
  });
}

export interface SetEntityImageInput extends EntityImageSlot {
  dataBase64: string;
  /** An asset's display code, for the optimistic index entry until the index is refetched. */
  displayCode?: string | null;
}

const describeError = (error: unknown) => (error instanceof Error ? error.message : String(error));
const sameSlot = (a: EntityImageSlot, b: EntityImageSlot) =>
  a.entityType === b.entityType && a.entityId === b.entityId && a.role === b.role;

export function useEntityImageMutations() {
  const queryClient = useQueryClient();
  const { t } = useTranslation("common");

  const showError = (role: EntityImageSlot["role"], error: unknown) => {
    toast({
      title: t(`image.error_save_failed_${role}`),
      description: describeError(error),
      variant: "destructive",
    });
  };

  const setImage = useMutation({
    mutationFn: ({ entityType, entityId, role, dataBase64 }: SetEntityImageInput) =>
      setEntityImage(entityType, entityId, role, dataBase64),
    onSuccess: (image: EntityImage, input) => {
      entityImageRegistry.prime(image.sha256, entityImageDataUri(image));
      queryClient.setQueryData<EntityImageSummary[]>(INDEX_KEY, (previous = []) => {
        const existing = previous.find((entry) => sameSlot(entry, input));
        const summary: EntityImageSummary = {
          entityType: image.entityType,
          entityId: image.entityId,
          role: image.role,
          displayCode: input.displayCode ?? existing?.displayCode ?? null,
          sha256: image.sha256,
          updatedAt: image.updatedAt,
        };
        return [...previous.filter((entry) => !sameSlot(entry, input)), summary];
      });
      void queryClient.invalidateQueries({ queryKey: INDEX_KEY });
      toast({ title: t(`image.saved_${input.role}`), variant: "success" });
    },
    onError: (error, input) => {
      logger.error(`Error saving ${input.entityType} image: ${describeError(error)}`);
      showError(input.role, error);
    },
  });

  const resetImage = useMutation({
    mutationFn: ({ entityType, entityId, role }: EntityImageSlot) =>
      deleteEntityImage(entityType, entityId, role),
    onSuccess: (_result, slot) => {
      queryClient.setQueryData<EntityImageSummary[]>(INDEX_KEY, (previous = []) =>
        previous.filter((entry) => !sameSlot(entry, slot)),
      );
      void queryClient.invalidateQueries({ queryKey: INDEX_KEY });
      toast({ title: t(`image.reset_done_${slot.role}`), variant: "success" });
    },
    onError: (error, slot) => {
      logger.error(`Error resetting ${slot.entityType} image: ${describeError(error)}`);
      showError(slot.role, error);
    },
  });

  return { setImage, resetImage };
}
