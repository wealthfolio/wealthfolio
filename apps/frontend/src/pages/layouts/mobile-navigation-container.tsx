import { syncTriggerCycle, updatePortfolio } from "@/adapters";
import { usePlatform } from "@/hooks/use-platform";
import { usePullToRefresh } from "@/hooks/use-pull-to-refresh";
import { useQueryClient } from "@tanstack/react-query";
import { Icons, Spinner } from "@wealthfolio/ui";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router-dom";
import { MobileStackOutlet } from "./mobile-stack/mobile-stack-outlet";
import { useIsPopupOpen } from "./navigation/native/use-is-popup-open";
import { useNativePullToRefresh } from "./navigation/native/use-native-pull-to-refresh";

export function MobileNavigationContainer() {
  const { t } = useTranslation();
  const { isIOS, isTauri } = usePlatform();
  const { pathname } = useLocation();
  const queryClient = useQueryClient();
  const onRefresh = useCallback(async () => {
    await updatePortfolio();
    await queryClient.invalidateQueries();
    await syncTriggerCycle().catch(() => undefined);
  }, [queryClient]);
  const [isRefreshing, pullToRefreshHandlers, ptr] = usePullToRefresh({ onRefresh });
  const nativePull = useNativePullToRefresh({
    webHandlers: pullToRefreshHandlers,
    // Settings have nothing to refresh.
    isEnabled: !isRefreshing && !/^\/settings(\/|$)/.test(pathname),
    label: t("common:layout.refreshing"),
    onRefresh,
  });

  return (
    <div className="relative flex min-h-0 w-full flex-1">
      <MobileStackOutlet
        scrollProps={isIOS && isTauri ? nativePull.handlers : pullToRefreshHandlers}
      />
      {nativePull.isRefreshing && <NativeSpinnerGuard onCovered={nativePull.hideSpinner} />}

      {/* Pull progress indicator: shows during pull before activation */}
      {!isRefreshing && ptr.isPulling && !ptr.isActivated && (
        <div className="pointer-events-none absolute top-[calc(env(safe-area-inset-top,0px)+0.25rem)] left-1/2 z-50 -translate-x-1/2">
          <div
            className="border-border/60 bg-background/70 text-muted-foreground flex items-center justify-center rounded-full border px-2 py-2 shadow-sm backdrop-blur-sm backdrop-saturate-125 transition-transform duration-75 ease-linear"
            style={{
              transform: `translateY(${Math.min(ptr.pullDistance * 0.5, 28)}px)`,
              opacity: 0.5 + Math.min(ptr.progress, 1) * 0.5,
            }}
          >
            <Icons.ArrowDown className="text-muted-foreground size-5" />
          </div>
        </div>
      )}

      {(isRefreshing || ptr.isActivated) && (
        <div className="pointer-events-none absolute top-[calc(env(safe-area-inset-top,0px)+2rem)] left-1/2 z-50 -translate-x-1/2">
          <div className="bg-background/80 text-muted-foreground flex items-center gap-2 rounded-full px-3 py-1 text-xs backdrop-blur-sm">
            <Spinner className="size-4" />

            <span>{t("common:layout.refreshing")}</span>
          </div>
        </div>
      )}
    </div>
  );
}

/**
 * Takes the native spinner away once a popup opens or another page shows during a refresh:
 * it is above the whole web view, so it would cover them. The refresh goes on.
 */
function NativeSpinnerGuard({ onCovered }: { onCovered: () => void }) {
  const isPopupOpen = useIsPopupOpen();
  const { key } = useLocation();
  const [refreshedKey] = useState(key);
  const isCovered = isPopupOpen || key !== refreshedKey;
  useEffect(() => {
    if (isCovered) onCovered();
  }, [isCovered, onCovered]);
  return null;
}
