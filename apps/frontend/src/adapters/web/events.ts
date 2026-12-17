// Web adapter - SSE Bridge and Event Listeners

import { logger, EVENTS_ENDPOINT } from "./core";
import { resolveApiUrl } from "./remote-base-url";
import type { EventCallback, UnlistenFn } from "../types";
import { matchesProfileScope, profileFetch, profileScope } from "@/features/profiles/session";

// ============================================================================
// Server-Sent Events Bridge
// ============================================================================
//
// Fetch-based SSE, not EventSource: EventSource cannot send an `Authorization`
// header, so in the Tauri shell — where the session is a Bearer <redacted> the
// WebView cookie jar drops — the stream 401'd forever, and EventSource's
// built-in reconnect re-fired the error on every attempt. The profile shell
// answers each `wealthfolio:event-stream-error` with a state refetch, so the
// 401 became a hot refetch loop. A `fetch` stream goes through `profileFetch`
// like every other adapter call (Bearer <redacted> when one is stored, cookie
// otherwise), and reconnects are explicit here: transient failures back off
// and retry, an auth failure announces itself once and then retries silently
// (a re-login within the backoff window reconnects the same stream).

const INITIAL_RECONNECT_DELAY_MS = 1_000;
const MAX_RECONNECT_DELAY_MS = 30_000;
/** A stream must stay open this long before it counts as a stable connection. */
const STABLE_CONNECTION_MS = 30_000;

class ServerEventBridge {
  private readonly listeners = new Map<string, Set<EventCallback<unknown>>>();
  private nextEventId = 0;
  private scope = "";
  /** Bumped by teardown so a stale run loop can never dispatch again. */
  private generation = 0;
  private running = false;
  private reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
  /** Wall-clock time the current stream's headers arrived. */
  private streamOpenedAtMs = 0;
  /** True once a live stream has been interrupted; cleared on reconnect. */
  private interrupted = false;
  /** True once an auth failure has been announced for this interruption. */
  private authFailureAnnounced = false;
  private abort: AbortController | null = null;

  constructor(private readonly url: string) {
    window.addEventListener("wealthfolio:profile-locked", () => {
      this.teardown();
      this.listeners.clear();
    });
  }

  listen<T>(eventName: string, handler: EventCallback<T>): Promise<UnlistenFn> {
    if (typeof window === "undefined" || typeof fetch === "undefined") {
      return Promise.reject(new Error("Fetch is not available in this environment."));
    }
    // Register first: the run loop stops when no listeners remain, so the
    // listener must exist before the loop starts.
    this.addListener(eventName, handler as EventCallback<unknown>);
    this.ensureConnection();
    const unlisten: UnlistenFn = () => {
      this.removeListener(eventName, handler as EventCallback<unknown>);
      return Promise.resolve();
    };
    return Promise.resolve(unlisten);
  }

  private ensureConnection() {
    if (this.running) {
      return;
    }
    this.running = true;
    this.scope = profileScope();
    const generation = ++this.generation;
    void this.runLoop(generation);
  }

  private async runLoop(generation: number): Promise<void> {
    while (generation === this.generation && this.listeners.size > 0) {
      this.abort = new AbortController();
      const signal = this.abort.signal;
      let response: Response;
      try {
        // Resolve lazily: the remote origin is only known once the first-run
        // setup has stored it, which happens after this module loads.
        response = await profileFetch(
          `${resolveApiUrl(this.url)}?profileScope=${encodeURIComponent(profileScope())}`,
          { signal },
        );
      } catch (error) {
        if (generation !== this.generation || signal.aborted) return;
        if (error instanceof Error && error.message === "PROFILE_LOCKED") return;
        if (error instanceof Error && error.message === "PROFILE_AUTH_REQUIRED") {
          // Session dead before headers: announce once, like the 401/403
          // branch below — otherwise every retry re-announces and the
          // profile shell refetches in a loop.
          this.noteInterruption(!this.authFailureAnnounced);
          this.authFailureAnnounced = true;
          await this.sleepBeforeRetry(signal);
          continue;
        }
        // Network failure before headers: an interruption like any other.
        this.noteInterruption(true);
        await this.sleepBeforeRetry(signal);
        continue;
      }
      if (generation !== this.generation || signal.aborted) return;

      if (!response.ok) {
        if (response.status === 401 || response.status === 403) {
          // Session dead: announce once (the profile shell wakes and takes
          // the login path) and keep retrying silently — a re-login inside
          // the backoff window reconnects this same stream. Never the old
          // behaviour of an error event per attempt.
          this.noteInterruption(!this.authFailureAnnounced);
          this.authFailureAnnounced = true;
        } else {
          this.noteInterruption(true);
        }
        await this.sleepBeforeRetry(signal);
        continue;
      }

      // Headers arrived: the stream is open. Record the open time but do
      // not reset the backoff yet — a server that answers HTTP 200 and
      // then closes the body at once would reset the delay on every
      // attempt, so retries would never grow toward the 30-second cap.
      if (this.interrupted) {
        this.interrupted = false;
        this.authFailureAnnounced = false;
        window.dispatchEvent(new Event("wealthfolio:event-stream-reconnected"));
      }
      this.streamOpenedAtMs = Date.now();
      try {
        await this.pump(response, signal, generation);
      } catch (error) {
        if (generation !== this.generation || signal.aborted) return;
        if (error instanceof Error && error.message === "PROFILE_LOCKED") return;
        logger.warn("Portfolio event stream error", error);
      }
      this.maybeResetReconnectDelay();
      if (generation !== this.generation || signal.aborted) return;
      // The server closed the stream (or the reader failed): an interruption.
      this.noteInterruption(true);
      await this.sleepBeforeRetry(signal);
    }
    // A stale loop must not clear a newer loop's running flag: teardown
    // during the retry sleep starts a new loop, and this one exiting
    // afterwards would otherwise leave `running` false while a loop runs
    // (and a later listener would start a second, duplicate loop).
    if (generation === this.generation) this.running = false;
  }

  /**
   * Restore the initial retry delay only once a connection has proved
   * stable. A stream that lived less than STABLE_CONNECTION_MS keeps the
   * backoff it had, so repeated quick closes still grow toward the cap.
   */
  private maybeResetReconnectDelay() {
    if (Date.now() - this.streamOpenedAtMs >= STABLE_CONNECTION_MS) {
      this.reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
    }
  }

  /** Mark the stream interrupted and, unless silenced, announce the error. */
  private noteInterruption(announce: boolean) {
    this.interrupted = true;
    if (announce) {
      logger.warn("Portfolio event stream error");
      // The server ends this stream when the profile session is revoked or
      // idle-expires; with no polling, this is how an untouched screen locks.
      window.dispatchEvent(new Event("wealthfolio:event-stream-error"));
    }
  }

  private async sleepBeforeRetry(signal: AbortSignal): Promise<void> {
    const delay = this.reconnectDelayMs;
    this.reconnectDelayMs = Math.min(delay * 2, MAX_RECONNECT_DELAY_MS);
    if (signal.aborted) return;
    await new Promise<void>((resolve) => {
      const timer = setTimeout(() => {
        signal.removeEventListener("abort", onAbort);
        resolve();
      }, delay);
      const onAbort = () => {
        clearTimeout(timer);
        resolve();
      };
      signal.addEventListener("abort", onAbort, { once: true });
    });
  }

  /** Read SSE frames from the response body and dispatch them by event name. */
  private async pump(response: Response, signal: AbortSignal, generation: number): Promise<void> {
    const reader = response.body?.getReader();
    if (!reader) return;
    const decoder = new TextDecoder();
    let buffer = "";
    try {
      for (;;) {
        if (generation !== this.generation || signal.aborted) return;
        const { done, value } = await reader.read();
        if (done) return;
        // A listener may have torn this generation down while the read was
        // in flight; never dispatch frames from a dead stream.
        if (generation !== this.generation || signal.aborted) return;
        // Real fetch bodies yield bytes; tolerate string chunks (tests, and
        // any stream that delivers text) rather than throwing in the decoder.
        buffer += typeof value === "string" ? value : decoder.decode(value, { stream: true });
        let match = /\r?\n\r?\n/.exec(buffer);
        while (match) {
          // A frame's own callback can unsubscribe the last listener and
          // subscribe a replacement: teardown aborts this generation, and
          // the remaining buffered frames must not reach the replacement
          // through the new listener map.
          if (generation !== this.generation || signal.aborted) return;
          const frame = buffer.slice(0, match.index);
          buffer = buffer.slice(match.index + match[0].length);
          this.dispatchFrame(frame);
          match = /\r?\n\r?\n/.exec(buffer);
        }
      }
    } finally {
      try {
        await reader.cancel();
      } catch {
        // Already closed or errored — nothing to cancel.
      }
      reader.releaseLock();
    }
  }

  private dispatchFrame(frame: string) {
    let eventName = "";
    const dataLines: string[] = [];
    for (const rawLine of frame.split("\n")) {
      const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
      if (line.startsWith(":")) continue; // Comment / keep-alive.
      const colon = line.indexOf(":");
      const field = colon === -1 ? line : line.slice(0, colon);
      const value = colon === -1 ? "" : line.slice(colon + 1).replace(/^ /, "");
      if (field === "event") eventName = value;
      else if (field === "data") dataLines.push(value);
    }
    if (!eventName) return;
    this.emit(eventName, this.parsePayload(dataLines.join("\n") || null));
  }

  private addListener(eventName: string, handler: EventCallback<unknown>) {
    const listeners = this.listeners.get(eventName) ?? new Set<EventCallback<unknown>>();
    listeners.add(handler);
    this.listeners.set(eventName, listeners);
  }

  private removeListener(eventName: string, handler: EventCallback<unknown>) {
    const listeners = this.listeners.get(eventName);
    if (!listeners) {
      return;
    }
    listeners.delete(handler);
    if (listeners.size === 0) {
      this.listeners.delete(eventName);
    }

    if (this.listeners.size === 0) {
      this.teardown();
    }
  }

  private teardown() {
    this.generation++;
    this.running = false;
    this.interrupted = false;
    this.authFailureAnnounced = false;
    this.reconnectDelayMs = INITIAL_RECONNECT_DELAY_MS;
    this.abort?.abort();
    this.abort = null;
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
