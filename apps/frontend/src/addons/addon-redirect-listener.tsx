import { getPlatform, isTauri, isWeb, listenAddonRedirect, logger } from "@/adapters";
import { matchesProfileScope } from "@/features/profiles/session";
import { useEffect } from "react";
import {
  cancelAllAddonRedirectFlows,
  deliverAddonRedirectCallback,
  mountAddonRedirectListener,
  pollAddonRedirectRelaysNow,
} from "./addon-redirect-flow";

function pollWhenVisible() {
  if (document.visibilityState === "visible") {
    pollAddonRedirectRelaysNow();
  }
}

/**
 * Receives addon sign-in callbacks for `navigation.startRedirectFlow`.
 * Mounted next to the link confirmation dialog, inside the profile shell, so
 * profile lock, sign-out and the profile screens unmount it, which cancels
 * every waiting flow and refuses new ones until it mounts again.
 */
export function AddonRedirectListener() {
  useEffect(() => {
    let cancelled = false;
    let stop: (() => void) | undefined;
    const start = async () => {
      // The web build polls the server relay of each flow instead of
      // listening for deep links. The tab usually waits in the background
      // while the user signs in, so it polls again as soon as it is shown.
      if (isWeb) {
        const unmount = mountAddonRedirectListener();
        document.addEventListener("visibilitychange", pollWhenVisible);
        stop = () => {
          document.removeEventListener("visibilitychange", pollWhenVisible);
          unmount();
        };
        return;
      }
      // Only the desktop app receives `wealthfolio://` deep links.
      const desktop = isTauri && (await getPlatform()).is_desktop;
      if (cancelled) {
        return;
      }
      if (!desktop) {
        stop = mountAddonRedirectListener(false);
        return;
      }
      // Flows can start only once the listener is in place, so none waits for
      // a callback that could not arrive.
      const unlisten = await listenAddonRedirect(({ payload }) => {
        // A protected profile can expire while the window stays open: the
        // native session must still be the one that started the flow.
        deliverAddonRedirectCallback(
          payload?.url,
          (scopeId) => payload?.scopeId === scopeId && matchesProfileScope(scopeId),
        );
      });
      if (cancelled) {
        void unlisten();
        return;
      }
      const unmount = mountAddonRedirectListener();
      stop = () => {
        unmount();
        void unlisten();
      };
    };
    start().catch(() => {
      logger.error("Failed to listen for addon sign-in results.");
    });
    // The lock event comes before the profile shell unmounts this component.
    window.addEventListener("wealthfolio:profile-locked", cancelAllAddonRedirectFlows);
    return () => {
      cancelled = true;
      window.removeEventListener("wealthfolio:profile-locked", cancelAllAddonRedirectFlows);
      stop?.();
    };
  }, []);

  return null;
}
