import { getPlatform, isTauri, listenAddonRedirect, logger } from "@/adapters";
import { matchesProfileScope } from "@/features/profiles/session";
import { useEffect } from "react";
import {
  cancelAllAddonRedirectFlows,
  deliverAddonRedirectCallback,
  mountAddonRedirectListener,
} from "./addon-redirect-flow";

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
      const unlisten = await listenAddonRedirect((event) => {
        deliverAddonRedirectCallback(event.payload, matchesProfileScope);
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
