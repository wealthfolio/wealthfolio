import { useSyncExternalStore } from "react";
import NotFoundPage from "@/pages/not-found";
import { isInitialAddonLoadSettled, subscribeToNavigationUpdates } from "./addons-runtime-context";
import { AddonRouteSkeleton } from "./iframe/addon-iframe-route";

/**
 * Renders unmatched add-on paths. While the first add-on load is running the
 * path may still gain its route (after a reload or unlock), so show the
 * loading skeleton instead of a brief 404.
 */
export function AddonRouteFallback() {
  const settled = useSyncExternalStore(subscribeToNavigationUpdates, isInitialAddonLoadSettled);

  if (settled) {
    return <NotFoundPage />;
  }
  return (
    <div className="relative h-full min-h-0 w-full overflow-hidden">
      <AddonRouteSkeleton />
    </div>
  );
}
