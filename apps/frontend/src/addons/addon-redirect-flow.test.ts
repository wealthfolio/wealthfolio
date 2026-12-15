import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const platform = vi.hoisted(() => ({ isTauri: true, isWeb: false }));
const relay = vi.hoisted(() => ({
  register: vi.fn<(addonId: string, state: string) => Promise<string>>(),
  poll: vi.fn<(flowId: string) => Promise<unknown>>(),
  release: vi.fn<(flowId: string) => Promise<void>>(),
}));

vi.mock("@/adapters", () => ({
  get isTauri() {
    return platform.isTauri;
  },
  get isWeb() {
    return platform.isWeb;
  },
  registerAddonRedirectFlow: relay.register,
  pollAddonRedirectFlow: relay.poll,
  releaseAddonRedirectFlow: relay.release,
}));

import {
  ADDON_REDIRECT_FLOW_TIMEOUT_MS,
  ADDON_REDIRECT_KEEP_ALIVE_MS,
  ADDON_REDIRECT_POLL_INTERVAL_MS,
  assertAddonRedirectFlowsAvailable,
  cancelAddonRedirectFlow,
  deliverAddonRedirectCallback,
  getAddonRedirectUri,
  mountAddonRedirectListener,
  normalizeAddonRedirectState,
  pollAddonRedirectRelaysNow,
  releaseAddonRedirectRelay,
  reserveAddonRedirectRelay,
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

  it("refuses flows on mobile with a fixed message", () => {
    unmount();
    unmount = mountAddonRedirectListener(false);
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in redirects are not available in the mobile app",
    );

    unmount();
    unmount = mountAddonRedirectListener();
    platform.isTauri = false;
    expect(() => assertAddonRedirectFlowsAvailable()).toThrow(
      "Sign-in redirects are not available in the mobile app",
    );
  });

  it("needs no server relay in the desktop app", () => {
    expect(reserveAddonRedirectRelay(ADDON, STATE)).toBeUndefined();
    expect(relay.register).not.toHaveBeenCalled();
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

describe("addon redirect flows on the web build", () => {
  let unmount: () => void;
  let nextFlowId = 0;
  // Timers are fake here: let pending promises and zero-delay timers run.
  const tick = () => vi.advanceTimersByTimeAsync(0);

  const pending = { status: "pending" } as const;
  const completed = (result: Record<string, unknown>) => ({ status: "completed", result });
  const httpError = (httpStatus: number) => Object.assign(new Error("Not Found"), { httpStatus });

  // Resolves once the flow waits; awaiting the flow itself would wait for it to end.
  async function startWebFlow(addonId = ADDON, state = STATE) {
    const reserved = reserveAddonRedirectRelay(addonId, state);
    expect(reserved).toBeDefined();
    await reserved!.ready;
    return [startAddonRedirectFlow(addonId, state, SCOPE, reserved)] as const;
  }

  beforeEach(() => {
    platform.isTauri = false;
    platform.isWeb = true;
    nextFlowId = 0;
    relay.register.mockImplementation(async () => `flow-${++nextFlowId}`);
    relay.poll.mockResolvedValue(pending);
    relay.release.mockResolvedValue(undefined);
    vi.useFakeTimers();
    unmount = mountAddonRedirectListener();
  });

  afterEach(async () => {
    unmount();
    // Releases go out once their registration settles: let them run here.
    await tick();
    vi.useRealTimers();
    platform.isWeb = false;
    platform.isTauri = true;
    vi.clearAllMocks();
  });

  it("gives each addon a callback page on this instance", () => {
    vi.stubGlobal("window", { location: { origin: "https://wealthfolio.example" } });
    try {
      expect(getAddonRedirectUri(ADDON)).toBe(
        `https://wealthfolio.example/addon-callback/${ADDON}`,
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("registers the relay before the flow starts and refuses a flow without one", async () => {
    expect(() => startAddonRedirectFlow(ADDON, STATE, SCOPE)).toThrow(
      "Sign-in results cannot be received right now",
    );

    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    expect(relay.register).toHaveBeenCalledExactlyOnceWith(ADDON, STATE);
    await reserved!.ready;
    const outcome = track(startAddonRedirectFlow(ADDON, STATE, SCOPE, reserved));
    await tick();
    expect(outcome.settled).toBe(false);
  });

  it("polls the relay and delivers its callback once", async () => {
    relay.poll
      .mockResolvedValueOnce(pending)
      .mockResolvedValueOnce(
        completed({ code: CODE, state: STATE, errorDescription: "Signed in" }),
      );
    const outcome = track(...(await startWebFlow()));

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);
    expect(relay.poll).toHaveBeenLastCalledWith("flow-1");
    expect(outcome.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);

    expect(outcome.value).toEqual({ code: CODE, state: STATE, errorDescription: "Signed in" });
    // The server handed the result out and forgot the flow: nothing to release.
    expect(relay.release).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS * 3);
    expect(relay.poll).toHaveBeenCalledTimes(2);
  });

  it("polls at once when asked, as when the tab is shown again", async () => {
    relay.poll.mockResolvedValueOnce(completed({ code: CODE, state: STATE }));
    const outcome = track(...(await startWebFlow()));

    pollAddonRedirectRelaysNow();
    await tick();

    expect(outcome.value).toEqual({ code: CODE, state: STATE });
  });

  it("drops a relayed callback whose state does not match", async () => {
    relay.poll.mockResolvedValueOnce(completed({ code: CODE, state: "state-fedcba9876543210" }));
    const outcome = track(...(await startWebFlow()));

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);

    expect(outcome.error?.message).toBe("The sign-in is no longer waiting");
  });

  it("ends the flow once the server no longer holds it, and retries other failures", async () => {
    relay.poll
      .mockRejectedValueOnce(new TypeError("Failed to fetch"))
      .mockRejectedValueOnce(httpError(503))
      .mockRejectedValueOnce(httpError(404));
    const outcome = track(...(await startWebFlow()));

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS * 2);
    expect(outcome.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);

    expect(outcome.error?.message).toBe("The sign-in is no longer waiting");
    expect(relay.release).not.toHaveBeenCalled();
  });

  it("releases the relay when the addon stops, when a new flow replaces it, and when the listener unmounts", async () => {
    const stopped = track(...(await startWebFlow()));
    cancelAddonRedirectFlow(ADDON);
    await tick();
    expect(stopped.error?.message).toBe("The sign-in was cancelled");
    expect(relay.release).toHaveBeenLastCalledWith("flow-1");

    const replaced = track(...(await startWebFlow()));
    const replacing = track(...(await startWebFlow()));
    await tick();
    expect(replaced.error?.message).toBe("Another sign-in replaced this one");
    expect(relay.release).toHaveBeenLastCalledWith("flow-2");

    unmount();
    await tick();
    expect(replacing.error?.message).toBe("The sign-in was cancelled");
    expect(relay.release).toHaveBeenLastCalledWith("flow-3");
    unmount = mountAddonRedirectListener();

    // No ended flow keeps polling.
    relay.poll.mockClear();
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS * 3);
    expect(relay.poll).not.toHaveBeenCalled();
  });

  it("ends the waiting flow as soon as a new relay is reserved, even with a poll answer on its way", async () => {
    const previous = track(...(await startWebFlow()));
    let answerPoll!: (status: ReturnType<typeof completed>) => void;
    relay.poll.mockReturnValueOnce(new Promise((resolve) => (answerPoll = resolve)));
    pollAddonRedirectRelaysNow();
    await tick();

    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    answerPoll(completed({ code: CODE, state: STATE }));
    await tick();

    expect(previous.error?.message).toBe("Another sign-in replaced this one");
    expect(relay.release).toHaveBeenCalledExactlyOnceWith("flow-1");
    releaseAddonRedirectRelay(reserved);
  });

  it("sends a registration only once the previous one of the same addon is answered", async () => {
    let finishFirst!: (flowId: string) => void;
    relay.register.mockReturnValueOnce(new Promise<string>((resolve) => (finishFirst = resolve)));
    // The user declines while the first registration is on its way.
    releaseAddonRedirectRelay(reserveAddonRedirectRelay(ADDON, STATE));
    const second = reserveAddonRedirectRelay(ADDON, "state-fedcba9876543210");
    await tick();
    expect(relay.register).toHaveBeenCalledTimes(1);

    finishFirst("flow-old");
    await tick();
    expect(relay.register).toHaveBeenCalledTimes(2);
    expect(relay.register).toHaveBeenLastCalledWith(ADDON, "state-fedcba9876543210");
    expect(relay.release).toHaveBeenCalledExactlyOnceWith("flow-old");
    await expect(second!.ready).resolves.toBeUndefined();
    releaseAddonRedirectRelay(second);
  });

  it("keeps the relay alive while the user reads the dialog, until the flow starts", async () => {
    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    await reserved!.ready;

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_KEEP_ALIVE_MS * 3);
    expect(relay.poll).toHaveBeenCalledTimes(3);
    expect(relay.poll).toHaveBeenCalledWith("flow-1");

    track(startAddonRedirectFlow(ADDON, STATE, SCOPE, reserved));
    relay.poll.mockClear();
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_KEEP_ALIVE_MS);
    // Only the flow's own polls remain.
    expect(relay.poll).toHaveBeenCalledTimes(
      ADDON_REDIRECT_KEEP_ALIVE_MS / ADDON_REDIRECT_POLL_INTERVAL_MS,
    );
  });

  it("delivers the result a keep-alive poll brings back after the user confirmed", async () => {
    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    await reserved!.ready;
    let answerKeepAlive!: (status: ReturnType<typeof completed>) => void;
    relay.poll.mockReturnValueOnce(new Promise((resolve) => (answerKeepAlive = resolve)));
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_KEEP_ALIVE_MS);
    expect(relay.poll).toHaveBeenCalledTimes(1);

    // The user confirms while that poll is on its way, and the callback
    // reaches the server before it does.
    const outcome = track(startAddonRedirectFlow(ADDON, STATE, SCOPE, reserved));
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);
    answerKeepAlive(completed({ code: CODE, state: STATE }));
    await tick();

    expect(outcome.value).toEqual({ code: CODE, state: STATE });
    expect(relay.poll).toHaveBeenCalledTimes(1);
    expect(relay.release).not.toHaveBeenCalled();
  });

  it("stops keeping a released relay alive", async () => {
    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    await reserved!.ready;
    releaseAddonRedirectRelay(reserved);

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_KEEP_ALIVE_MS * 3);
    expect(relay.poll).not.toHaveBeenCalled();
  });

  it("releases the relay when it times out", async () => {
    const outcome = track(...(await startWebFlow()));

    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_FLOW_TIMEOUT_MS);

    expect(outcome.error?.message).toBe("The sign-in did not complete in time");
    expect(relay.release).toHaveBeenCalledExactlyOnceWith("flow-1");
  });

  it("releases a relay whose flow never starts, once its registration finishes", async () => {
    let finishRegistration!: (flowId: string) => void;
    relay.register.mockReturnValueOnce(
      new Promise<string>((resolve) => (finishRegistration = resolve)),
    );
    const reserved = reserveAddonRedirectRelay(ADDON, STATE);
    releaseAddonRedirectRelay(reserved);
    releaseAddonRedirectRelay(reserved);
    finishRegistration("flow-late");
    await tick();

    expect(relay.release).toHaveBeenCalledExactlyOnceWith("flow-late");
  });

  it("reports a failed registration without the server's error", async () => {
    relay.register.mockRejectedValueOnce(new Error(`server said ${STATE}`));
    const reserved = reserveAddonRedirectRelay(ADDON, STATE);

    await expect(reserved!.ready).rejects.toThrow("Sign-in results cannot be received right now");
    releaseAddonRedirectRelay(reserved);
    await tick();
    expect(relay.release).not.toHaveBeenCalled();
  });

  it("never puts the code or state in an error", async () => {
    relay.poll.mockResolvedValueOnce(completed({ code: CODE, state: "state-fedcba9876543210" }));
    const errors: Error[] = [];
    void (await startWebFlow())[0].catch((error: Error) => errors.push(error));
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);
    relay.poll.mockRejectedValueOnce(httpError(404));
    void (await startWebFlow())[0].catch((error: Error) => errors.push(error));
    await vi.advanceTimersByTimeAsync(ADDON_REDIRECT_POLL_INTERVAL_MS);

    expect(errors).toHaveLength(2);
    for (const error of errors) {
      expect(error.message).not.toContain(CODE);
      expect(error.message).not.toContain(STATE);
    }
  });
});
