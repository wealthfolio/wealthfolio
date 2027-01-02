import i18n from "i18next";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { QueryKeys } from "@/lib/query-keys";

import { getSpendingSettings, updateSpendingSettings } from "../adapters/settings";
import { invalidateSpendingCaches } from "../lib/invalidation";
import type { SpendingSettings, SpendingSettingsUpdate } from "../types";

export function useSpendingSettings() {
  const query = useQuery<SpendingSettings, Error>({
    queryKey: [QueryKeys.SPENDING_SETTINGS],
    queryFn: getSpendingSettings,
    staleTime: 60_000,
  });

  return {
    settings: query.data,
    isEnabled: query.data?.enabled ?? false,
    accountIds: query.data?.accountIds ?? [],
    excludedCategoryIds: query.data?.excludedCategoryIds ?? [],
    excludedIncomeCategoryIds: query.data?.excludedIncomeCategoryIds ?? [],
    isLoading: query.isLoading,
    error: query.error,
  };
}

/**
 * `silent` skips the hook's own toasts for callers that fold this write into a
 * larger action and report the outcome once themselves.
 */
export function useSpendingSettingsMutation({ silent = false }: { silent?: boolean } = {}) {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: (update: SpendingSettingsUpdate) => updateSpendingSettings(update),
    onSuccess: (data) => {
      queryClient.setQueryData([QueryKeys.SPENDING_SETTINGS], data);
      // Account opt-in changes the universe of cash activities — invalidate every
      // spending-scoped cache so each view refetches with the new account_ids.
      invalidateSpendingCaches(queryClient);
      queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITY_DATA] });
      // The choice is stored on each account.
      queryClient.invalidateQueries({ queryKey: [QueryKeys.ACCOUNTS] });
      if (!silent) toast.success(i18n.t("common:notifications.spending_settings_updated"));
    },
    onError: () => {
      if (!silent) toast.error(i18n.t("common:notifications.failed_to_update_spending_settings"));
    },
  });
}
