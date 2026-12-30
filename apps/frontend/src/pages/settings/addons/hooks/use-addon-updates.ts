import i18n from "i18next";
import { useState, useCallback, useMemo } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useToast } from "@wealthfolio/ui/components/ui/use-toast";
import { checkAddonUpdate, checkAllAddonUpdates, setAddonUpdateCheck } from "@/adapters";
import type { AddonUpdateCheckResult } from "@wealthfolio/addon-sdk";
import type { InstalledAddon } from "@/adapters";
import { QueryKeys } from "@/lib/query-keys";

interface UseAddonUpdatesOptions {
  installedAddons?: InstalledAddon[];
  autoCheck?: boolean;
}

const NO_RESULTS: AddonUpdateCheckResult[] = [];

export function useAddonUpdates(options: UseAddonUpdatesOptions = {}) {
  const { installedAddons = [], autoCheck = false } = options;
  const queryClient = useQueryClient();
  const [isCheckingUpdates, setIsCheckingUpdates] = useState(false);
  const [lastUpdateCheck, setLastUpdateCheck] = useState<Date | null>(null);
  const { toast } = useToast();
  const queryKey = useMemo(
    () => [
      QueryKeys.ADDON_AUTO_UPDATE_CHECK,
      installedAddons.map((addon) => `${addon.metadata.id}@${addon.metadata.version}`),
    ],
    [installedAddons],
  );

  // Auto-check query that runs when addons are loaded
  const { data: updateResults = NO_RESULTS, isFetching: isAutoChecking } = useQuery({
    queryKey,
    queryFn: async () => {
      const results = await checkAllAddonUpdates();
      setLastUpdateCheck(new Date());

      // Show notification if updates are available
      const hasUpdates = results.some((r) => r.updateInfo.updateAvailable);
      const criticalUpdates = results.filter(
        (r) => r.updateInfo.updateAvailable && r.updateInfo.isCritical,
      );

      if (criticalUpdates.length > 0) {
        toast({
          title: i18n.t("common:notifications.critical_updates_available"),
          description: i18n.t("settings:messages.addonCriticalUpdates", {
            count: criticalUpdates.length,
          }),
          variant: "destructive",
        });
      } else if (hasUpdates) {
        const updateCount = results.filter((r) => r.updateInfo.updateAvailable).length;
        toast({
          title: i18n.t("common:notifications.updates_available"),
          description: i18n.t("settings:messages.addonUpdates", { count: updateCount }),
        });
      }

      return results;
    },
    enabled: autoCheck && installedAddons.length > 0,
    staleTime: 5 * 60 * 1000, // 5 minutes
    refetchOnWindowFocus: false,
    refetchOnMount: true,
    placeholderData: keepPreviousData,
  });

  // Results stay until the next check ends. Until then, leave out a GitHub
  // release that no longer matches the user's choice, the installed version or
  // the repository.
  const currentResults = useMemo(
    () =>
      updateResults.filter(
        ({ addonId, updateInfo: { currentVersion, releaseUrl } }) =>
          !releaseUrl ||
          installedAddons.some(
            ({ metadata, updateCheckRepository }) =>
              metadata.id === addonId &&
              metadata.updateCheckEnabled &&
              metadata.version === currentVersion &&
              releaseUrl.startsWith(`https://github.com/${updateCheckRepository}/`),
          ),
      ),
    [updateResults, installedAddons],
  );

  const checkSingleAddonUpdate = useCallback(
    async (addonId: string) => {
      try {
        // Let a running check of all add-ons end first: it is older, and would
        // replace this answer.
        await queryClient
          .getQueryCache()
          .find({ queryKey })
          ?.promise?.catch(() => undefined);
        const result = await checkAddonUpdate(addonId);

        queryClient.setQueryData<AddonUpdateCheckResult[]>(queryKey, (results = []) => [
          ...results.filter((r) => r.addonId !== addonId),
          result,
        ]);

        return result;
      } catch (error) {
        console.error(`Error checking update for addon ${addonId}:`, error);
        toast({
          title: i18n.t("common:notifications.update_check_failed"),
          description: i18n.t("settings:messages.addonCheckFailed", { addon: addonId }),
          variant: "destructive",
        });
        throw error;
      }
    },
    [queryClient, queryKey, toast],
  );

  const updateCheckMutation = useMutation({
    mutationFn: ({ addonId, enabled }: { addonId: string; enabled: boolean }) =>
      setAddonUpdateCheck(addonId, enabled),
    onSuccess: async (metadata, { addonId, enabled }) => {
      // Show the saved choice before the switch is usable again: a list fetch
      // started earlier, or a failed refetch, would make it jump back.
      await queryClient.cancelQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
      queryClient.setQueryData<InstalledAddon[]>([QueryKeys.INSTALLED_ADDONS], (addons) =>
        addons?.map((addon) => (addon.metadata.id === addonId ? { ...addon, metadata } : addon)),
      );
      void queryClient.invalidateQueries({ queryKey: [QueryKeys.INSTALLED_ADDONS] });
      if (enabled) {
        // Reports its own failure.
        checkSingleAddonUpdate(addonId).catch(() => undefined);
      }
    },
    onError: (error) => {
      console.error("Error saving the add-on update check:", error);
      toast({
        title: i18n.t("settings:settings_update_error_title"),
        description: i18n.t("settings:settings_update_error_description"),
        variant: "destructive",
      });
    },
    networkMode: "always",
  });

  const checkAllUpdates = useCallback(async () => {
    try {
      setIsCheckingUpdates(true);
      const results = await checkAllAddonUpdates();
      queryClient.setQueryData(queryKey, results);
      setLastUpdateCheck(new Date());

      // Show notification if updates are available
      const hasUpdates = results.some((r) => r.updateInfo.updateAvailable);
      const criticalUpdates = results.filter(
        (r) => r.updateInfo.updateAvailable && r.updateInfo.isCritical,
      );

      if (criticalUpdates.length > 0) {
        toast({
          title: i18n.t("common:notifications.critical_updates_available"),
          description: i18n.t("settings:messages.addonCriticalUpdates", {
            count: criticalUpdates.length,
          }),
          variant: "destructive",
        });
      } else if (hasUpdates) {
        const updateCount = results.filter((r) => r.updateInfo.updateAvailable).length;
        toast({
          title: i18n.t("common:notifications.updates_available"),
          description: i18n.t("settings:messages.addonUpdates", { count: updateCount }),
        });
      }

      return results;
    } catch (error) {
      console.error("Error checking all addon updates:", error);
      toast({
        title: i18n.t("common:notifications.update_check_failed"),
        description: i18n.t("common:notifications.addon_update_check_error"),
        variant: "destructive",
      });
      throw error;
    } finally {
      setIsCheckingUpdates(false);
    }
  }, [queryClient, queryKey, toast]);

  const getUpdateResult = useCallback(
    (addonId: string) => {
      return currentResults.find((r) => r.addonId === addonId);
    },
    [currentResults],
  );

  const hasUpdates = useCallback(() => {
    return currentResults.some((r) => r.updateInfo.updateAvailable);
  }, [currentResults]);

  const getUpdateCount = useCallback(() => {
    return currentResults.filter((r) => r.updateInfo.updateAvailable).length;
  }, [currentResults]);

  const getCriticalUpdateCount = useCallback(() => {
    return currentResults.filter((r) => r.updateInfo.updateAvailable && r.updateInfo.isCritical)
      .length;
  }, [currentResults]);

  const clearUpdateResult = useCallback(
    (addonId: string) => {
      queryClient.setQueryData<AddonUpdateCheckResult[]>(queryKey, (results) =>
        results?.filter((r) => r.addonId !== addonId),
      );
    },
    [queryClient, queryKey],
  );

  const clearAllUpdateResults = useCallback(() => {
    queryClient.setQueryData<AddonUpdateCheckResult[]>(queryKey, []);
  }, [queryClient, queryKey]);

  return {
    // State
    updateResults: currentResults,
    isCheckingUpdates: isCheckingUpdates || isAutoChecking,
    lastUpdateCheck,
    savingUpdateCheckAddonId: updateCheckMutation.isPending
      ? updateCheckMutation.variables.addonId
      : null,

    // Actions
    handleSetUpdateCheck: updateCheckMutation.mutate,
    checkSingleAddonUpdate,
    checkAllUpdates,
    clearUpdateResult,
    clearAllUpdateResults,

    // Computed values
    getUpdateResult,
    hasUpdates,
    getUpdateCount,
    getCriticalUpdateCount,
  };
}
