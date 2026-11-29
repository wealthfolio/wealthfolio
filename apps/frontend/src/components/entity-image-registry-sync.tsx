import { useEffect } from "react";

import { useEntityImageIndex } from "@/hooks/use-entity-images";
import { entityImageRegistry } from "@/lib/entity-image-registry";

/**
 * Feeds the uploaded-image index from react-query into the module registry
 * that avatars and covers read synchronously. Renders nothing. Mount once,
 * inside the authenticated tree (the index lists the user's records).
 */
export function EntityImageRegistrySync() {
  const { data } = useEntityImageIndex();

  useEffect(() => {
    if (data) entityImageRegistry.setIndex(data);
  }, [data]);

  useEffect(() => () => entityImageRegistry.reset(), []);

  return null;
}
