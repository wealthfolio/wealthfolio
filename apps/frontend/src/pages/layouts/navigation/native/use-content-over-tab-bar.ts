import { isPopupOfShownScreen } from "@/pages/layouts/mobile-stack/popup-scope";
import { topScreen } from "@/pages/layouts/mobile-stack/stack-model";
import { useMobileStack } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { useEffect, useState } from "react";

// A modal sheet or dialog: its backdrop covers the whole page.
const BACKDROPS = ["sheet", "dialog", "alert-dialog"]
  .map((name) => `[data-slot="${name}-overlay"]`)
  .join();
const POPUPS = [
  "select",
  "popover",
  "dropdown-menu",
  "dropdown-menu-sub",
  "combobox",
  "hover-card",
  "tooltip",
]
  .map((name) => `[data-slot="${name}-content"]`)
  .join();

function isContentOverTabBar(barHeight: number, topScreenId: string | undefined) {
  const shown = (selector: string) =>
    Array.from(document.querySelectorAll(selector)).filter((popup) =>
      isPopupOfShownScreen(popup, topScreenId),
    );
  if (shown(BACKDROPS).length > 0) return true;
  const barTop = window.innerHeight - barHeight;
  return shown(POPUPS).some((popup) => popup.getBoundingClientRect().bottom > barTop);
}

/**
 * Whether a modal's backdrop, or a popup, is on screen where the native tab bar is. The
 * bar is above the whole web view, so it has to hide for them to be seen. Popups inside
 * an add-on's frame can't be detected.
 */
export function useContentOverTabBar(barHeight: number | null) {
  const [isCovered, setIsCovered] = useState(false);
  const stack = useMobileStack();
  const topScreenId = stack ? topScreen(stack.state)?.id : undefined;

  useEffect(() => {
    if (barHeight === null) return;
    let frame = 0;
    const check = () => {
      frame = 0;
      setIsCovered(isContentOverTabBar(barHeight, topScreenId));
    };
    const scheduleCheck = () => {
      frame ||= requestAnimationFrame(check);
    };
    check();
    const observer = new MutationObserver(scheduleCheck);
    observer.observe(document.body, { childList: true, subtree: true });
    // An open popup follows its anchor as the page scrolls.
    document.addEventListener("scroll", scheduleCheck, { capture: true, passive: true });
    window.addEventListener("resize", scheduleCheck);
    return () => {
      observer.disconnect();
      document.removeEventListener("scroll", scheduleCheck, { capture: true });
      window.removeEventListener("resize", scheduleCheck);
      cancelAnimationFrame(frame);
    };
  }, [barHeight, topScreenId]);

  return isCovered;
}
