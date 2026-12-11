import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const platform = vi.hoisted(() => ({ isTauri: true }));

vi.mock("@/adapters", () => ({
  get isTauri() {
    return platform.isTauri;
  },
}));

import {
  ADDON_REDIRECT_FLOW_TIMEOUT_MS,
  assertAddonRedirectFlowsAvailable,
  cancelAddonRedirectFlow,
  deliverAddonRedirectCallback,
  getAddonRedirectUri,
  mountAddonRedirectListener,
  normalizeAddonRedirectState,
  startAddonRedirectFlow,
} from "./addon-redirect-flow";

const ADDON = "bank-addon";
const STATE = "state-0123456789abcdef";
const SCOPE = "scope-1";
const CODE = "very-secret-code";
const callback = (query: string, addonId = ADDON) =>
  `wealthfolio://addon/${addonId}/callback?${query}`;
const currentScope = (scopeId: string) => scopeId === SCOPE;

// Settles to the result or the error, so tests can check pending flows too.
function track<T>(promise: Promise<T>) {
  const outcome: { value?: T; error?: Error; settled: boolean } = { settled: false };
  promise.then(
    (value) => Object.assign(outcome, { value, settled: true }),
    (error: Error) => Object.assign(outcome, { error, settled: true }),
  );
  return outcome;
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("addon redirect flows", () => {
  let unmount: () => void;

  beforeEach(() => {
    platform.isTauri = true;
    unmount = mountAddonRedirectListener();
  });

  afterEach(() => {
    unmount();
    vi.useRealTimers();
  });

  it("gives each addon its own callback address", () => {
    expect(getAddonRedirectUri(ADDON)).toBe("wealthfolio://addon/bank-addon/callback");
  });

  it("accepts only URL-safe states of 16 to 512 characters", () => {
    expect(normalizeAddonRedirectState(STATE)).toBe(STATE);
    expect(normalizeAddonRedirectState("a".repeat(512))).toBe("a".repeat(512));
    for (const state of [
      "short",
      "a".repeat(513),
      "with space 0123456789",
      "a/b+c=0123456789",
      42,
    ]) {
      expect(() => normalizeAddonRedirectState(state)).toThrow("16 to 512 URL-safe characters");
    }
    try {
      normalizeAddonRedirectState("secret state 0123456789");
    } catch (error) {
      expect((error as Error).message).not.toContain("secret");
    }
  });

  it("delivers the parsed callback once to the flow that waits for it", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}&extra=1`), currentScope);
    await flush();
    expect(flow.value).toEqual({ code: CODE, state: STATE });

    // A replay finds no flow, even for a new one of the same addon.
    const next = track(startAddonRedirectFlow(ADDON, "another-state-0123456789", SCOPE));
    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), currentScope);
    await flush();
    expect(next.settled).toBe(false);
  });

  it("delivers provider errors", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    deliverAddonRedirectCallback(
      callback(`error=access_denied&error_description=User%20cancelled&state=${STATE}`),
      currentScope,
    );
    await flush();

    expect(flow.value).toEqual({
      state: STATE,
      error: "access_denied",
      errorDescription: "User cancelled",
    });
  });

  it("drops callbacks with another state and keeps waiting", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    for (const query of [
      `code=${CODE}&state=state-0123456789abcdeX`,
      `code=${CODE}&state=${STATE}x`,
      `code=${CODE}`,
      `code=${CODE}&state=`,
    ]) {
      deliverAddonRedirectCallback(callback(query), currentScope);
    }
    await flush();
    expect(flow.settled).toBe(false);

    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), currentScope);
    await flush();
    expect(flow.value?.code).toBe(CODE);
  });

  it("delivers only to the addon named in the callback route", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    deliverAddonRedirectCallback(
      callback(`code=${CODE}&state=${STATE}`, "other-addon"),
      currentScope,
    );
    await flush();

    expect(flow.settled).toBe(false);
  });

  it("requires the exact callback route", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    const query = `code=${CODE}&state=${STATE}`;

    for (const url of [
      `wealthfolio://ADDON/${ADDON}/callback?${query}`,
      `WEALTHFOLIO://addon/${ADDON}/callback?${query}`,
      `wealthfolio://addon/${ADDON}/callback/?${query}`,
      `wealthfolio://addon/${ADDON}/callbackx?${query}`,
      `wealthfolio://addon/${ADDON}/other?${query}`,
      `wealthfolio://addon/x/../${ADDON}/callback?${query}`,
      `wealthfolio://addon/%62ank-addon/callback?${query}`,
      `wealthfolio://addon:1/${ADDON}/callback?${query}`,
      `wealthfolio://user@addon/${ADDON}/callback?${query}`,
      `wealthfolio://addon/${ADDON}/callback?${query}#fragment`,
      `wealthfolio://addon/${ADDON}/callback#${query}`,
      `wealthfolio://auth/${ADDON}/callback?${query}`,
      `https://addon/${ADDON}/callback?${query}`,
      `wealthfolio://addon/${ADDON}/callback?${query}&pad=${"a".repeat(4096)}`,
      `wealthfolio://addon/${ADDON}/callback?${query}&state=${STATE}`,
      `wealthfolio://addon/${ADDON}/callback?${query}&code=other`,
      42,
      undefined,
    ]) {
      deliverAddonRedirectCallback(url, currentScope);
    }
    await flush();

    expect(flow.settled).toBe(false);
  });

  it("replaces the waiting flow of the same addon, whose callback no longer counts", async () => {
    const first = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    const second = track(startAddonRedirectFlow(ADDON, "second-state-0123456789", SCOPE));
    await flush();
    expect(first.error?.message).toBe("Another sign-in replaced this one");

    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), currentScope);
    await flush();
    expect(second.settled).toBe(false);

    deliverAddonRedirectCallback(
      callback(`code=${CODE}&state=second-state-0123456789`),
      currentScope,
    );
    await flush();
    expect(second.value?.state).toBe("second-state-0123456789");
  });

  it("expires after 10 minutes and drops a late callback", async () => {
    vi.useFakeTimers();
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_FLOW_TIMEOUT_MS - 1);
    expect(flow.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(flow.error?.message).toBe("The sign-in did not complete in time");

    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), currentScope);
    await vi.advanceTimersByTimeAsync(0);
    expect(flow.value).toBeUndefined();
  });

  it("cancels only the flow of the addon that stops", async () => {
    const own = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    const other = track(startAddonRedirectFlow("other-addon", STATE, SCOPE));

    cancelAddonRedirectFlow(ADDON);
    await flush();

    expect(own.error?.message).toBe("The sign-in was cancelled");
    expect(other.settled).toBe(false);
    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), currentScope);
    await flush();
    expect(own.value).toBeUndefined();
  });

  it("cancels a flow whose profile session ended instead of delivering it", async () => {
    const flow = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));

    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), () => false);
    await flush();

    expect(flow.value).toBeUndefined();
    expect(flow.error?.message).toBe("The sign-in was cancelled");
  });

  it("cancels every flow and refuses new ones once the listener unmounts", async () => {
    const own = track(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    const other = track(startAddonRedirectFlow("other-addon", STATE, SCOPE));

    unmount();
    await flush();

    expect(own.error?.message).toBe("The sign-in was cancelled");
    expect(other.error?.message).toBe("The sign-in was cancelled");
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in results cannot be received right now",
    );
    expect(() => startAddonRedirectFlow(ADDON, STATE, SCOPE)).toThrow(
      "Sign-in results cannot be received right now",
    );
    unmount = mountAddonRedirectListener();
  });

  it("refuses flows on web and mobile with a fixed message", () => {
    unmount();
    unmount = mountAddonRedirectListener(false);
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in redirects are available only in the desktop app",
    );

    unmount();
    unmount = mountAddonRedirectListener();
    platform.isTauri = false;
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in redirects are available only in the desktop app",
    );
  });

  it("never puts the callback, code or state in an error", async () => {
    const errors: Error[] = [];
    const collect = (promise: Promise<unknown>) =>
      promise.catch((error: Error) => errors.push(error));

    vi.useFakeTimers();
    void collect(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    void collect(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    deliverAddonRedirectCallback(callback(`code=${CODE}&state=${STATE}`), () => false);
    void collect(startAddonRedirectFlow(ADDON, STATE, SCOPE));
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_FLOW_TIMEOUT_MS);

    expect(errors).toHaveLength(3);
    for (const error of errors) {
      expect(error.message).not.toContain(CODE);
      expect(error.message).not.toContain(STATE);
      expect(error.message).not.toContain("wealthfolio://");
    }
  });
});
