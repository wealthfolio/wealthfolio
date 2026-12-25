import { isPopupOfShownScreen } from "@/pages/layouts/mobile-stack/popup-scope";
import { topScreen } from "@/pages/layouts/mobile-stack/stack-model";
import { useMobileStack } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { useEffect, useState } from "react";

// The popups of `@wealthfolio/ui`. A select's stays in the page once it has been used, so
// what tells is `data-open`.
const POPUPS = [
  "sheet-overlay",
  "dialog-overlay",
  "alert-dialog-overlay",
  "select-content",
  "popover-content",
  "dropdown-menu-content",
  "combobox-content",
  "hover-card-content",
  "tooltip-content",
]
  .map((slot) => `[data-slot="${slot}"][data-open]`)
  .join();

/**
 * Whether the page shows a dialog, menu or other popup. The native tab bar hides for
 * these: it is above the whole web view, so it would cover them, and a tap on it is not
 * the tap outside that closes them. Popups inside an add-on's frame can't be detected.
 */
export function useIsPopupOpen() {
  const [isOpen, setIsOpen] = useState(false);
  const stack = useMobileStack();
  const topScreenId = stack ? topScreen(stack.state)?.id : undefined;

  useEffect(() => {
    let frame = 0;
    const check = () => {
      frame = 0;
      const popups = Array.from(document.querySelectorAll(POPUPS));
      setIsOpen(popups.some((popup) => isPopupOfShownScreen(popup, topScreenId)));
    };
    check();
    const observer = new MutationObserver(() => {
      frame ||= requestAnimationFrame(check);
    });
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      attributeFilter: ["data-open"],
    });
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [topScreenId]);

  return isOpen;
}
