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

function isContentOverTabBar(barHeight: number) {
  if (document.querySelector(BACKDROPS)) return true;
  const barTop = window.innerHeight - barHeight;
  return Array.from(document.querySelectorAll(POPUPS)).some((popup) => {
    const rect = popup.getBoundingClientRect();
    // A popup of a screen kept under the current one has no box.
    return rect.height > 0 && rect.bottom > barTop;
  });
}

/**
 * Whether a modal's backdrop, or a popup, is on screen where the native tab bar is. The
 * bar is above the whole web view, so it has to hide for them to be seen. Popups inside
 * an add-on's frame can't be detected.
 */
export function useContentOverTabBar(barHeight: number | null) {
  const [isCovered, setIsCovered] = useState(false);

  useEffect(() => {
    if (barHeight === null) return;
    let frame = 0;
    const check = () => {
      frame = 0;
      setIsCovered(isContentOverTabBar(barHeight));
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
  }, [barHeight]);

  return isCovered;
}
