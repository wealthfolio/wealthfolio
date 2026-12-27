import { useState, useEffect } from "react";

const STORAGE_KEY = "privacy-settings";
const EVENT_NAME = "wf:privacy-changed";

export interface BalancePrivacyHook {
  isBalanceHidden: boolean;
  toggleBalanceVisibility: () => void;
}

// Stands in for localStorage where it is blocked: the add-on sandbox, which the
// host tells about the setting.
let hiddenWithoutStorage = false;

export function readBalanceHidden(): boolean {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    return stored ? JSON.parse(stored) : false;
  } catch {
    return hiddenWithoutStorage;
  }
}

export function setBalanceHidden(isBalanceHidden: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(isBalanceHidden));
  } catch {
    hiddenWithoutStorage = isBalanceHidden;
  }

  // Notify other hook instances in the same window immediately
  try {
    window.dispatchEvent(new CustomEvent(EVENT_NAME, { detail: { isBalanceHidden } }));
  } catch {
    // no-op
  }
}

export function subscribeToBalanceHidden(listener: (isBalanceHidden: boolean) => void) {
  // Listen for localStorage changes from other contexts (main app, other addons)
  const handleStorageChange = (e: StorageEvent) => {
    if (e.key === STORAGE_KEY && e.newValue !== null) {
      try {
        listener(JSON.parse(e.newValue));
      } catch {
        listener(false);
      }
    }
  };

  // Also listen for in-document changes (same window) via a custom event
  const handleLocalEvent = (e: Event) => {
    try {
      const detail = (e as CustomEvent).detail as { isBalanceHidden?: boolean } | undefined;
      if (detail && typeof detail.isBalanceHidden === "boolean") {
        listener(detail.isBalanceHidden);
      }
    } catch {
      // no-op
    }
  };

  window.addEventListener("storage", handleStorageChange);
  window.addEventListener(EVENT_NAME, handleLocalEvent as EventListener);

  return () => {
    window.removeEventListener("storage", handleStorageChange);
    window.removeEventListener(EVENT_NAME, handleLocalEvent as EventListener);
  };
}

/**
 * Custom hook for managing balance privacy across the Wealthfolio ecosystem.
 *
 * This hook provides a consistent way to handle balance privacy in both the main app
 * and addons by using localStorage as the source of truth. It automatically syncs
 * across different contexts when privacy settings change. Inside an addon the host
 * passes the setting in, and toggling only affects that addon, not the app.
 *
 * @returns Object containing isBalanceHidden state and toggleBalanceVisibility function
 *
 * @example
 * ```tsx
 * import { useBalancePrivacy } from '@wealthfolio/ui';
 *
 * function MyComponent() {
 *   const { isBalanceHidden, toggleBalanceVisibility } = useBalancePrivacy();
 *
 *   return (
 *     <div>
 *       <span>{isBalanceHidden ? '••••' : '$1,234.56'}</span>
 *       <button onClick={toggleBalanceVisibility}>
 *         {isBalanceHidden ? 'Show' : 'Hide'} Balance
 *       </button>
 *     </div>
 *   );
 * }
 * ```
 */
export function useBalancePrivacy(): BalancePrivacyHook {
  const [isBalanceHidden, setIsBalanceHidden] = useState(readBalanceHidden);

  useEffect(() => {
    // A screen kept hidden (React <Activity>) drops these listeners and adds
    // them back when it is shown again: read the setting first, so balances
    // hidden or shown in the meantime are hidden or shown here too.
    setIsBalanceHidden(readBalanceHidden());

    return subscribeToBalanceHidden(setIsBalanceHidden);
  }, []);

  const toggleBalanceVisibility = () => {
    const newValue = !isBalanceHidden;
    setIsBalanceHidden(newValue);
    setBalanceHidden(newValue);
  };

  return {
    isBalanceHidden,
    toggleBalanceVisibility,
  };
}
