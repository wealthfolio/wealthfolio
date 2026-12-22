import { matchesProfileScope } from "@/features/profiles/session";

export const DATABASE_STATE_CHANGED = "database-state-changed";

// Event Listeners
import type {
  EventCallback as TauriEventCallback,
  UnlistenFn as TauriUnlistenFn,
} from "@tauri-apps/api/event";
import { onBackButtonPress } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { getCurrent } from "@tauri-apps/plugin-deep-link";

import type { EventCallback, UnlistenFn } from "../types";

// Helper to adapt Tauri's event callback to our unified type
const adaptCallback = <T>(handler: EventCallback<T>): TauriEventCallback<T> => {
  return (event) => {
    if (/^(portfolio:|market:|asset:|broker:|device-sync:|goal:)/.test(event.event)) {
      const payload = event.payload as { scopeId?: string; data?: T };
      if (!payload?.scopeId || !matchesProfileScope(payload.scopeId)) return;
      handler({ event: event.event, payload: payload.data as T, id: event.id });
      return;
    }
    handler({ event: event.event, payload: event.payload, id: event.id });
  };
};

// Helper to adapt Tauri's unlisten function to our unified type.
// The try-catch guards against a Tauri race condition where unlisten is called
// before the listen_js_script has executed in the webview (e.g. React strict mode
// cleanup), causing "listeners[eventId].handlerId" to be undefined.
const adaptUnlisten = (unlisten: TauriUnlistenFn): UnlistenFn => {
  return async () => {
    try {
      unlisten();
    } catch {
      // Listener was never fully registered or already removed — safe to ignore.
    }
  };
};

/**
 * Android's Back button (hardware or gesture). While a handler is registered
 * the app decides what Back does; without one, Android goes back in the
 * WebView's history or leaves the app. Other platforms never call it.
 */
export const listenBackButton = async (handler: () => void): Promise<UnlistenFn> => {
  const listener = await onBackButtonPress(() => handler());
  return async () => {
    try {
      await listener.unregister();
    } catch {
      // Already removed — safe to ignore.
    }
  };
};

export const listenFileDropHover = async <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("tauri://file-drop-hover", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenFileDrop = async <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("tauri://file-drop", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenFileDropCancelled = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("tauri://file-drop-cancelled", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenPortfolioUpdateStart = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("portfolio:update-start", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenPortfolioUpdateComplete = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("portfolio:update-complete", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenDatabaseRestored = async <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("database-restored", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

/** Restore operation changes for the active profile, from any window. */
export const listenDeviceSyncRestore = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("device-sync:restore-operation", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

/** Fired immediately after device sync applies pulled changes or a restore. */
export const listenDeviceSyncPullComplete = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("device-sync:pull-complete", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export const listenPortfolioUpdateError = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("portfolio:update-error", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

export async function listenMarketSyncComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("market:sync-complete", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenMarketSyncStart<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("market:sync-start", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenMarketSyncError<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("market:sync-error", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenAssetClassificationsChanged<T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> {
  const unlisten = await listen<T>("asset:classifications-changed", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenBrokerSyncStart<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("broker:sync-start", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenBrokerSyncComplete<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("broker:sync-complete", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenBrokerSyncError<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("broker:sync-error", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export async function listenNavigateToRoute<T>(handler: EventCallback<T>): Promise<UnlistenFn> {
  const unlisten = await listen<T>("navigate-to-route", adaptCallback(handler));
  return adaptUnlisten(unlisten);
}

export const getCurrentDeepLinks = async (): Promise<string[]> => {
  return (await getCurrent()) ?? [];
};

export const listenDeepLink = async <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("deep-link-received", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};

// Addon sign-in callbacks, sent by the deep link handler to this window only.
/** `scopeId` is the native profile session when the callback arrived, null once it expired. */
export interface AddonRedirectEvent {
  url: string;
  scopeId: string | null;
}

export const listenAddonRedirect = async (
  handler: EventCallback<AddonRedirectEvent>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<AddonRedirectEvent>(
    "addon-redirect-received",
    adaptCallback(handler),
  );
  return adaptUnlisten(unlisten);
};

export const listenGoalSummariesUpdated = async <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  const unlisten = await listen<T>("goal:summaries-updated", adaptCallback(handler));
  return adaptUnlisten(unlisten);
};
