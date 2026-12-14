// Entity Image Commands
import type {
  EntityImage,
  EntityImageRole,
  EntityImageSummary,
  EntityImageType,
} from "@/lib/types";

import { invoke } from "./platform";

/**
 * List every uploaded image whose owner exists (metadata only, no bytes).
 */
export const listEntityImages = async (): Promise<EntityImageSummary[]> => {
  return invoke<EntityImageSummary[]>("list_entity_images", {});
};

/**
 * Get one uploaded image with its bytes, or null when there is none.
 */
export const getEntityImage = async (
  entityType: EntityImageType,
  entityId: string,
  role: EntityImageRole,
): Promise<EntityImage | null> => {
  const image = await invoke<EntityImage | null | undefined>("get_entity_image", {
    entityType,
    entityId,
    role,
  });
  return image ?? null;
};

/**
 * Create or replace an uploaded image: a PNG logo or a JPEG cover, as base64.
 */
export const setEntityImage = async (
  entityType: EntityImageType,
  entityId: string,
  role: EntityImageRole,
  dataBase64: string,
): Promise<EntityImage> => {
  return invoke<EntityImage>("set_entity_image", {
    entityType,
    entityId,
    role,
    payload: { dataBase64 },
  });
};

/**
 * Remove an uploaded image (the owner falls back to its default image).
 */
export const deleteEntityImage = async (
  entityType: EntityImageType,
  entityId: string,
  role: EntityImageRole,
): Promise<void> => {
  return invoke<void>("delete_entity_image", { entityType, entityId, role });
};
