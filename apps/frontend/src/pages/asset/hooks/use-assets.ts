import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";

import { getAssets } from "@/adapters";
import { isAlternativeAssetKind } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import { Asset } from "@/lib/types";

export function useAssets(enabled = true) {
  const { data, isLoading, isSuccess, isError, error } = useQuery<Asset[], Error>({
    queryKey: [QueryKeys.ASSETS],
    queryFn: getAssets,
    enabled,
  });

  // Memoized so callers can depend on the list.
  const filteredAssets = useMemo(
    () =>
      (data ?? []).filter((asset) => {
        // Filter out FX kinds
        if (asset.kind === "FX") {
          return false;
        }

        // Filter out alternative assets (property, vehicle, collectible, etc.)
        if (isAlternativeAssetKind(asset.kind)) {
          return false;
        }

        return true;
      }),
    [data],
  );

  return { assets: filteredAssets, isLoading, isSuccess, isError, error };
}
