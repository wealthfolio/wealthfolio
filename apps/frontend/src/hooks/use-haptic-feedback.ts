import { useCallback } from "react";
import { readProfilePreference, usePersistentState } from "./use-persistent-state";
import { usePlatform } from "./use-platform";

type HapticsModule = typeof import("@tauri-apps/plugin-haptics");

let hapticsModulePromise: Promise<HapticsModule> | null = null;

async function loadHapticsModule(): Promise<HapticsModule> {
  hapticsModulePromise ??= import("@tauri-apps/plugin-haptics");
  return hapticsModulePromise;
}

const HAPTIC_FEEDBACK_KEY = "haptic-feedback";

/** Settings → Appearance: whether the app vibrates on this device. On until switched off. */
export function useHapticFeedbackSetting() {
  return usePersistentState(HAPTIC_FEEDBACK_KEY, true);
}

/** Read at each use, so that the many callers don't all follow the setting. */
export function isHapticFeedbackOff() {
  try {
    return readProfilePreference(HAPTIC_FEEDBACK_KEY) === "false";
  } catch {
    return false;
  }
}

/**
 * Hook to trigger haptic feedback on mobile devices
 * @returns A function to trigger haptic feedback
 */
export function useHapticFeedback() {
  const { isMobile, isTauri } = usePlatform();

  const triggerHaptic = useCallback(() => {
    if (!isMobile || !isTauri || isHapticFeedbackOff()) {
      return;
    }

    void (async () => {
      try {
        const haptics = await loadHapticsModule();
        if (typeof haptics.selectionFeedback === "function") {
          await haptics.selectionFeedback();
          return;
        }

        if (typeof haptics.impactFeedback === "function") {
          await haptics.impactFeedback("medium");
        }
      } catch (unknownError) {
        if (import.meta.env.DEV) {
          console.warn("Haptic feedback unavailable:", unknownError);
        }
      }
    })();
  }, [isMobile, isTauri]);

  const triggerHapticPattern = useCallback(
    (count = 3, intervalMs = 80) => {
      if (!isMobile || !isTauri || isHapticFeedbackOff()) {
        return;
      }

      void (async () => {
        try {
          const haptics = await loadHapticsModule();
          const hasVibrate = typeof haptics.vibrate === "function";

          if (hasVibrate) {
            await haptics.vibrate(50);
            for (let i = 1; i < count; i++) {
              await new Promise((resolve) => setTimeout(resolve, intervalMs));
              await haptics.vibrate(50);
            }
          } else if (typeof haptics.impactFeedback === "function") {
            await haptics.impactFeedback("medium");
            for (let i = 1; i < count; i++) {
              await new Promise((resolve) => setTimeout(resolve, intervalMs));
              await haptics.impactFeedback("medium");
            }
          }
        } catch (unknownError) {
          if (import.meta.env.DEV) {
            console.warn("Haptic feedback unavailable:", unknownError);
          }
        }
      })();
    },
    [isMobile, isTauri],
  );

  return { triggerHaptic, triggerHapticPattern };
}
