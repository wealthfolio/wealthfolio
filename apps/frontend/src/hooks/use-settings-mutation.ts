import { logger, updateSettings } from "@/adapters";
import { toast } from "@wealthfolio/ui/components/ui/use-toast";
import { QueryKeys } from "@/lib/query-keys";
import { invalidatePerformanceCaches } from "@/lib/performance-cache";
import { invalidateSpendingCaches } from "@/features/spending/lib/invalidation";
import { Settings } from "@/lib/types";
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";

// Appearance changes show the moment they apply, so saving them needs no confirmation.
// The return method only picks which of the returns already loaded to show.
const appearanceKeys = new Set([
  "theme",
  "themeId",
  "gainColors",
  "font",
  "textSize",
  "menuBarVisible",
  "defaultReturnMetric",
  "accountOrder",
]);

const UPDATE_SETTINGS_KEY = [QueryKeys.SETTINGS, "update"];

class RiskFreeSecurityUnconfirmedError extends Error {}

/** True while any settings save is pending, from wherever it was started. */
export function useIsSavingSettings() {
  return useIsMutating({ mutationKey: UPDATE_SETTINGS_KEY }) > 0;
}

export function useSettingsMutation(
  setSettings: React.Dispatch<React.SetStateAction<Settings | null>>,
  applySettingsToDocument: (newSettings: Settings) => void | Promise<void>,
) {
  const queryClient = useQueryClient();
  const { t, i18n } = useTranslation();
  return useMutation({
    mutationKey: UPDATE_SETTINGS_KEY,
    mutationFn: updateSettings,
    onSuccess: async (updatedSettings, variables) => {
      queryClient.invalidateQueries({ queryKey: [QueryKeys.SETTINGS] });
      if ("baseCurrency" in variables || "timezone" in variables) {
        invalidatePerformanceCaches(queryClient);
      } else if ("riskFreeRatePercent" in variables || "riskFreeAssetId" in variables) {
        // Sharpe and Sortino come with the performance results, measured
        // against the rate when they are read. A read still on its way may
        // have measured against the old rate, and would settle as fresh after
        // the change: cancel it first, so the refetch reads the new one.
        const performanceKeys = [[QueryKeys.PERFORMANCE_HISTORY], [QueryKeys.PERFORMANCE_SUMMARY]];
        await Promise.all(
          performanceKeys.map((queryKey) => queryClient.cancelQueries({ queryKey })),
        );
        for (const queryKey of performanceKeys) {
          queryClient.invalidateQueries({ queryKey });
        }
      }
      if ("baseCurrency" in variables || "timezone" in variables) {
        // Spending responses carry amounts converted into the base currency,
        // so a change leaves every cached page denominated in the old one.
        // The timezone matters for the same reason: the server dates each
        // conversion by the activity's day *in that zone*, so a row near
        // midnight converts at a different rate once the zone moves. Neither
        // setting travels in the request, so nothing else would evict them.
        invalidateSpendingCaches(queryClient);
      }
      if ("timezone" in variables) {
        queryClient.invalidateQueries({ queryKey: [QueryKeys.RETIREMENT_OVERVIEW] });
        queryClient.invalidateQueries({ queryKey: [QueryKeys.SAVE_UP_OVERVIEW] });
        queryClient.invalidateQueries({ queryKey: [QueryKeys.SAVE_UP_PREVIEW] });
        // Loan payments are dated by their day in that zone, as are the date
        // ranges of activity searches, including a loan's payment candidates.
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ALTERNATIVE_HOLDINGS] });
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ASSET_DATA] });
        queryClient.invalidateQueries({ queryKey: [QueryKeys.ACTIVITIES] });
      }
      setSettings(updatedSettings);
      await applySettingsToDocument(updatedSettings);
      // The response can reflect another save that committed after this one.
      const { riskFreeAssetId } = variables;
      if (riskFreeAssetId && updatedSettings.riskFreeAssetId !== riskFreeAssetId) {
        throw new RiskFreeSecurityUnconfirmedError(
          "Settings response did not confirm the risk-free security",
        );
      }
      // Don't show toast during onboarding
      const isOnboarding =
        "onboardingCompleted" in variables || !updatedSettings.onboardingCompleted;
      const appearanceOnly = Object.keys(variables).every((key) => appearanceKeys.has(key));
      if (!isOnboarding && !appearanceOnly) {
        try {
          await i18n.loadLanguages(updatedSettings.language);
        } catch {
          // changeLanguage handles the configured fallback locale.
        }
        const translate = i18n.getFixedT(updatedSettings.language);
        toast({
          title: translate("settings:settings_updated_title"),
          description: translate("settings:settings_updated_description"),
          variant: "success",
          duration: 1000,
        });
      }
    },
    onError: (error) => {
      logger.error(`Error updating settings: ${error}`);
      toast({
        title: t("settings:settings_update_error_title"),
        description:
          error instanceof RiskFreeSecurityUnconfirmedError
            ? t("settings:risk_free_security_unconfirmed")
            : t("settings:settings_update_error_description"),
        variant: "destructive",
      });
    },
  });
}
