import { syncTriggerCycle } from "@/adapters";
import { useEffect, useRef } from "react";
import { syncStorage } from "../storage/keyring";

const ACTIVE_APP_SYNC_THROTTLE_MS = 30_000;
const VISIBLE_SYNC_INTERVAL_MS = 60_000;
const NON_OK_BACKOFF_MS = 10 * 60_000;

const QUIET_NON_OK_STATUSES = new Set([
  "paused",
  "update_required",
  "subscription_required",
  "key_version_mismatch",
  "device_revoked",
]);

interface UseActiveAppSyncTriggerOptions {
  enabled: boolean;
  paused?: boolean;
  requireWindowFocusForInterval?: boolean;
}

type ActiveAppSyncReason = "focus" | "online" | "visible";

export function useActiveAppSyncTrigger({
  enabled,
  paused = false,
  requireWindowFocusForInterval = false,
}: UseActiveAppSyncTriggerOptions) {
  // The backend starts the background sync loop on app startup; seed the
  // throttle so startup focus/online events do not queue a duplicate cycle.
  const lastAttemptAtRef = useRef(Date.now());
  const lastOnlineRecoveryAttemptAtRef = useRef(Number.NEGATIVE_INFINITY);
  const suppressUntilRef = useRef(0);
  const lastAttemptFailedRef = useRef(false);
  const inFlightRef = useRef(false);

  useEffect(() => {
    if (!paused) {
      suppressUntilRef.current = 0;
    }
  }, [paused]);

  useEffect(() => {
    if (!enabled || paused) {
      return;
    }

    const triggerSync = (reason: ActiveAppSyncReason) => {
      const now = Date.now();
      if (reason !== "online" && now < suppressUntilRef.current) {
        return;
      }
      const shouldBypassThrottle =
        reason === "online" &&
        lastAttemptFailedRef.current &&
        now - lastOnlineRecoveryAttemptAtRef.current >= ACTIVE_APP_SYNC_THROTTLE_MS;
      if (inFlightRef.current) {
        return;
      }
      if (!shouldBypassThrottle && now - lastAttemptAtRef.current < ACTIVE_APP_SYNC_THROTTLE_MS) {
        return;
      }

      lastAttemptAtRef.current = now;
      if (shouldBypassThrottle) {
        lastOnlineRecoveryAttemptAtRef.current = now;
      }
      inFlightRef.current = true;
      void (async () => {
        const deviceId = await syncStorage.getDeviceId();
        if (!deviceId) {
          lastAttemptFailedRef.current = false;
          return;
        }

        const rootKey = await syncStorage.getRootKey();
        if (!rootKey) {
          lastAttemptFailedRef.current = false;
          return;
        }

        const result = await syncTriggerCycle();
        lastAttemptFailedRef.current = false;
        if (result && QUIET_NON_OK_STATUSES.has(result.status)) {
          suppressUntilRef.current = Date.now() + NON_OK_BACKOFF_MS;
        } else {
          suppressUntilRef.current = 0;
        }
      })()
        .catch(() => {
          lastAttemptFailedRef.current = true;
        })
        .finally(() => {
          inFlightRef.current = false;
        });
    };

    const isActiveForInterval = () =>
      document.visibilityState === "visible" &&
      (!requireWindowFocusForInterval || document.hasFocus());

    const handleVisibilityChange = () => {
      if (isActiveForInterval()) {
        triggerSync("visible");
      }
    };
    const handleFocus = () => {
      if (document.visibilityState === "visible") {
        triggerSync("focus");
      }
    };
    const handleOnline = () => triggerSync("online");
    const visibleIntervalId = window.setInterval(() => {
      if (isActiveForInterval()) {
        triggerSync("visible");
      }
    }, VISIBLE_SYNC_INTERVAL_MS);

    document.addEventListener("visibilitychange", handleVisibilityChange);
    window.addEventListener("focus", handleFocus);
    window.addEventListener("online", handleOnline);

    return () => {
      document.removeEventListener("visibilitychange", handleVisibilityChange);
      window.removeEventListener("focus", handleFocus);
      window.removeEventListener("online", handleOnline);
      window.clearInterval(visibleIntervalId);
    };
  }, [enabled, paused, requireWindowFocusForInterval]);
}
