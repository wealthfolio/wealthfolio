import { profileScope, matchesProfileScope } from "@/features/profiles/session";
// Web adapter - SSE Bridge and Event Listeners

import { logger, EVENTS_ENDPOINT } from "./core";
import type { EventCallback, UnlistenFn } from "../types";

// ============================================================================
// Server-Sent Events Bridge
// ============================================================================

class ServerEventBridge {
  private eventSource: EventSource | null = null;
  private readonly listeners = new Map<string, Set<EventCallback<unknown>>>();
  private readonly eventHandlers = new Map<string, EventListener>();
  private nextEventId = 0;
  private scope = "";

  constructor(private readonly url: string) {
    window.addEventListener("wealthfolio:profile-locked", () => {
      this.teardown();
      this.listeners.clear();
    });
  }

  listen<T>(eventName: string, handler: EventCallback<T>): Promise<UnlistenFn> {
    if (typeof window === "undefined" || typeof EventSource === "undefined") {
      return Promise.reject(new Error("EventSource is not available in this environment."));
    }
    this.ensureConnection();
    this.addListener(eventName, handler as EventCallback<unknown>);
    const unlisten: UnlistenFn = () => {
      this.removeListener(eventName, handler as EventCallback<unknown>);
      return Promise.resolve();
    };
    return Promise.resolve(unlisten);
  }

  /** Resolves once the stream is open, or after `timeoutMs` if it does not open. */
  whenOpen(timeoutMs: number): Promise<void> {
    const source = this.eventSource;
    if (!source || source.readyState === EventSource.OPEN) return Promise.resolve();
    return new Promise((resolve) => {
      const done = () => {
        clearTimeout(timer);
        source.removeEventListener("open", done);
        resolve();
      };
      const timer = setTimeout(done, timeoutMs);
      source.addEventListener("open", done);
    });
  }

  private ensureConnection() {
    if (this.eventSource) {
      return;
    }
    this.scope = profileScope();
    this.eventSource = new EventSource(
      `${this.url}?profileScope=${encodeURIComponent(profileScope())}`,
      { withCredentials: true },
    );
    let interrupted = false;
    this.eventSource.onopen = () => {
      if (interrupted) {
        interrupted = false;
        window.dispatchEvent(new Event("wealthfolio:event-stream-reconnected"));
      }
    };
    this.eventSource.onerror = (error) => {
      interrupted = true;
      logger.warn("Portfolio event stream error", error);
      // The server ends this stream when the profile session is revoked or
      // idle-expires; with no polling, this is how an untouched screen locks.
      window.dispatchEvent(new Event("wealthfolio:event-stream-error"));
    };
  }

  private addListener(eventName: string, handler: EventCallback<unknown>) {
    const listeners = this.listeners.get(eventName) ?? new Set<EventCallback<unknown>>();
    listeners.add(handler);
    this.listeners.set(eventName, listeners);

    if (!this.eventHandlers.has(eventName) && this.eventSource) {
      const listener = (event: MessageEvent) => {
        const payload = this.parsePayload(event.data);
        this.emit(eventName, payload);
      };
      this.eventSource.addEventListener(eventName, listener as EventListener);
      this.eventHandlers.set(eventName, listener as EventListener);
    }
  }

  private removeListener(eventName: string, handler: EventCallback<unknown>) {
    const listeners = this.listeners.get(eventName);
    if (!listeners) {
      return;
    }
    listeners.delete(handler);
    if (listeners.size === 0) {
      this.listeners.delete(eventName);
      const registered = this.eventHandlers.get(eventName);
      if (registered && this.eventSource) {
        this.eventSource.removeEventListener(eventName, registered);
      }
      this.eventHandlers.delete(eventName);
    }

    if (this.listeners.size === 0) {
      this.teardown();
    }
  }

  private teardown() {
    if (!this.eventSource) {
      return;
    }
    this.eventHandlers.forEach((handler, name) => {
      this.eventSource?.removeEventListener(name, handler);
    });
    this.eventHandlers.clear();
    this.eventSource.close();
    this.eventSource = null;
  }

  private parsePayload(raw: string | null): unknown {
    if (raw === null || raw === undefined || raw.length === 0 || raw === "null") {
      return null;
    }
    try {
      return JSON.parse(raw);
    } catch (_err) {
      return raw;
    }
  }

  private emit(eventName: string, payload: unknown) {
    if (!matchesProfileScope(this.scope)) return;
    const listeners = this.listeners.get(eventName);
    if (!listeners || listeners.size === 0) {
      return;
    }
    const eventObject = {
      event: eventName,
      id: ++this.nextEventId,
      payload,
    };
    listeners.forEach((listener) => {
      listener(eventObject);
    });
  }
}

const portfolioEventBridge = new ServerEventBridge(EVENTS_ENDPOINT);

/**
 * The server does not replay events: a request made before the stream is open can miss
 * the ones it causes. A stream that never opens only delays the request.
 */
export const waitForEventStream = (): Promise<void> => portfolioEventBridge.whenOpen(5000);

// ============================================================================
// Event Listeners
// ============================================================================

export const listenPortfolioUpdateStart = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("portfolio:update-start", handler);
};

export const listenPortfolioUpdateComplete = <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("portfolio:update-complete", handler);
};

export const listenPortfolioUpdateError = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("portfolio:update-error", handler);
};

export const listenMarketSyncStart = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("market:sync-start", handler);
};

export const listenMarketSyncComplete = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("market:sync-complete", handler);
};

export const listenMarketSyncError = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("market:sync-error", handler);
};

/** Restore operation changes for this profile, including from other tabs. */
export const listenDeviceSyncRestore = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("device-sync:restore-operation", handler);
};

export const listenAssetClassificationsChanged = <T>(
  handler: EventCallback<T>,
): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("asset:classifications-changed", handler);
};

// Desktop-only features - no-op in web
const noopUnlisten: UnlistenFn = () => Promise.resolve();

// Android app only; in a browser, Back is the browser's history back.
export const listenBackButton = (_handler: () => void): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const listenFileDropHover = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const listenFileDrop = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const listenFileDropCancelled = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const listenDatabaseRestored = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const listenNavigateToRoute = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

export const getCurrentDeepLinks = (): Promise<string[]> => {
  return Promise.resolve([]);
};

export const listenDeepLink = <T>(_handler: EventCallback<T>): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

// The web build receives no deep links.
export interface AddonRedirectEvent {
  url: string;
  scopeId: string | null;
}

export const listenAddonRedirect = (
  _handler: EventCallback<AddonRedirectEvent>,
): Promise<UnlistenFn> => {
  return Promise.resolve(noopUnlisten);
};

// Broker sync events
export const listenBrokerSyncStart = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("broker:sync-start", handler);
};

export const listenBrokerSyncComplete = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("broker:sync-complete", handler);
};

export const listenBrokerSyncError = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("broker:sync-error", handler);
};

export const listenGoalSummariesUpdated = <T>(handler: EventCallback<T>): Promise<UnlistenFn> => {
  return portfolioEventBridge.listen("goal:summaries-updated", handler);
};
