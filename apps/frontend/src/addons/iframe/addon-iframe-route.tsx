import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { useLocation, useParams } from "react-router-dom";
import { cn } from "@/lib/utils";
import { activationCoordinator } from "@/addons/activation-coordinator";
import {
  addonIframeManager,
  type AddonDialogBackdrop,
  type AddonRouteRenderStatus,
} from "./addon-iframe-manager";
import { useTranslation } from "react-i18next";
import { cardSurfaceClassName } from "@wealthfolio/ui/components/ui/card";

interface AddonIframeRouteProps {
  addonId: string;
  routeId: string;
}

export function AddonIframeRoute({ addonId, routeId }: AddonIframeRouteProps) {
  const { t } = useTranslation();
  const containerRef = useRef<HTMLDivElement>(null);
  const location = useLocation();
  const params = useParams();
  const [routeStatus, setRouteStatus] = useState<AddonRouteRenderStatus>({ status: "idle" });
  // True once the runtime is booted, attached and subscribed; the location
  // effect below must no-op until then (attach/updateRoute throw otherwise).
  const [ready, setReady] = useState(false);
  const [activationError, setActivationError] = useState<string | null>(null);
  // Bumped by the error-panel retry so a failed activation can be re-attempted.
  const [retryNonce, setRetryNonce] = useState(0);
  const activationEpoch = useSyncExternalStore(
    activationCoordinator.subscribeToActivationEpoch,
    activationCoordinator.getPublishedActivationEpoch,
    activationCoordinator.getPublishedActivationEpoch,
  );
  const dialogBackdrop = useSyncExternalStore(
    addonIframeManager.subscribeDialogBackdrop,
    () => addonIframeManager.getDialogBackdrop(addonId),
    () => null,
  );

  // Mount: ensure the addon runtime is activated (lazy addons boot here on
  // first visit; pinned addons already have a runtime so this resolves
  // immediately), then attach + subscribe.
  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container) {
      return undefined;
    }

    let cancelled = false;
    let unsubscribe: (() => void) | undefined;
    setReady(false);
    setActivationError(null);

    activationCoordinator
      .activateView(addonId)
      .then((activated) => {
        // Ignore a resolution that lands after the effect was cleaned up
        // (unmount or addonId change) to avoid touching a torn-down runtime.
        if (cancelled) {
          return;
        }
        if (!activated) {
          setActivationError(t("common:addon_start_failed", { id: addonId }));
          return;
        }
        unsubscribe = addonIframeManager.subscribeRouteStatus(addonId, setRouteStatus);
        addonIframeManager.attachRoute(addonId, container);
        setReady(true);
      })
      .catch(() => {
        if (cancelled) {
          return;
        }
        setActivationError(t("common:addon_start_failed", { id: addonId }));
      });

    return () => {
      cancelled = true;
      setReady(false);
      unsubscribe?.();
      addonIframeManager.detachRoute(addonId, container);
    };
  }, [addonId, retryNonce, activationEpoch, t]);

  // Render the active route on location change. No-op until the runtime is
  // ready; runs once `ready` flips true to perform the initial render.
  useLayoutEffect(() => {
    if (!ready) {
      return;
    }
    // The runtime can be stopped underneath a mounted route — e.g. a
    // whole-world addon reload (settings save/toggle) stops every iframe and
    // re-boots only pinned addons, leaving lazy addons down. Self-heal: drop
    // back to the activation path and re-boot on demand instead of calling
    // into a dead runtime (which throws and takes the React tree with it).
    if (!addonIframeManager.hasRuntime(addonId)) {
      setReady(false);
      setRetryNonce((nonce) => nonce + 1);
      return;
    }
    const routeLocation = {
      hash: location.hash,
      params,
      pathname: location.pathname,
      search: location.search,
    };
    try {
      setRouteStatus(addonIframeManager.getRouteStatus(addonId, routeId, routeLocation));
      addonIframeManager.updateRoute(addonId, routeId, routeLocation);
    } catch {
      // Runtime died between the check above and the call (stop race) —
      // same self-heal path.
      setReady(false);
      setRetryNonce((nonce) => nonce + 1);
    }
  }, [ready, addonId, routeId, location.hash, location.pathname, location.search, params]);

  const isActivating = !ready && activationError === null;
  const isColdLoading = isActivating || (routeStatus.status === "rendering" && routeStatus.cold);
  const errorMessage =
    activationError ?? (routeStatus.status === "error" ? routeStatus.error : undefined);
  const isError = errorMessage !== undefined;

  const handleRetry = () => {
    if (activationError !== null) {
      setActivationError(null);
      setRetryNonce((nonce) => nonce + 1);
      return;
    }
    addonIframeManager.retryRoute(addonId);
  };

  return (
    <div
      className="relative h-full min-h-0 w-full overflow-hidden"
      data-addon-route-viewport="true"
    >
      <div
        ref={containerRef}
        className={cn(
          "h-full min-h-0 w-full overflow-hidden transition-opacity duration-150",
          isColdLoading && "opacity-0",
        )}
        data-addon-id={addonId}
        data-addon-route-id={routeId}
      />
      {isColdLoading ? <AddonRouteSkeleton /> : null}
      {isError ? (
        <AddonRouteError addonId={addonId} error={errorMessage} onRetry={handleRetry} />
      ) : null}
      {dialogBackdrop
        ? createPortal(
            <AddonDialogBackdropVeil
              box={dialogBackdrop}
              onDismiss={() => addonIframeManager.dismissDialogBackdrop(addonId)}
            />,
            document.body,
          )
        : null}
    </div>
  );
}

// Dims the host while the addon shows a modal dialog, like the host's own
// dialog backdrop. The addon's backdrop already covers its frame, so the veil
// leaves a hole there: the frame stays reachable and is not dimmed twice.
// A click on the veil only drops the veil: it reaches nothing underneath and
// leaves the addon's dialog open, so a dialog that never reports closing
// cannot lock the host, even without a keyboard.
// The box is in viewport coordinates, which have no reading direction.
function AddonDialogBackdropVeil({
  box,
  onDismiss,
}: {
  box: AddonDialogBackdrop;
  onDismiss: () => void;
}) {
  const right = box.left + box.width;
  const bottom = box.top + box.height;
  const hole = [
    `${box.left}px ${box.top}px`,
    `${right}px ${box.top}px`,
    `${right}px ${bottom}px`,
    `${box.left}px ${bottom}px`,
    `${box.left}px ${box.top}px`,
  ].join(", ");
  return (
    <div
      aria-hidden="true"
      data-addon-dialog-backdrop=""
      onClick={onDismiss}
      className="animate-in fade-in-0 fixed inset-0 isolate z-50 bg-black/10 duration-100 supports-backdrop-filter:backdrop-blur-xs"
      style={{ clipPath: `polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, ${hole})` }}
    />
  );
}

function AddonRouteSkeleton() {
  const { t } = useTranslation();
  return (
    <div
      className="bg-background text-foreground absolute inset-0 px-6 py-5"
      aria-label={t("common:addon_loading")}
      aria-live="polite"
    >
      <div className="space-y-6">
        <div className="bg-muted h-9 w-72 max-w-full animate-pulse rounded-md" />
        <div className="bg-muted h-5 w-[min(28rem,70%)] animate-pulse rounded-md" />
        <div className="grid gap-4 md:grid-cols-3">
          <div className="bg-muted/80 h-28 animate-pulse rounded-md" />
          <div className="bg-muted/80 h-28 animate-pulse rounded-md" />
          <div className="bg-muted/80 h-28 animate-pulse rounded-md" />
        </div>
        <div className="bg-muted/60 h-64 animate-pulse rounded-md" />
      </div>
    </div>
  );
}

function AddonRouteError({
  addonId,
  error,
  onRetry,
}: {
  addonId: string;
  error: string;
  onRetry: () => void;
}) {
  const { t } = useTranslation();
  return (
    <div className="bg-background/95 text-foreground absolute inset-0 px-6 py-5">
      <div className={cn(cardSurfaceClassName, "max-w-xl p-4")}>
        <h2 className="text-lg font-semibold">{t("common:addon_load_failed")}</h2>
        <p className="text-muted-foreground mt-1 text-xs">{addonId}</p>
        <p className="text-muted-foreground mt-2 text-sm whitespace-pre-line">{error}</p>
        <button
          type="button"
          className="bg-primary text-primary-foreground hover:bg-primary/90 mt-4 rounded-md px-3 py-2 text-sm font-medium"
          onClick={onRetry}
        >
          {t("common:retry")}
        </button>
      </div>
    </div>
  );
}
