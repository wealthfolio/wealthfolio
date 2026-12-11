// Routes a sign-in redirect back to the addon that started it, for
// `navigation.startRedirectFlow`. Flows live in memory only, here in the host
// window where addon runtimes run: one flow per addon, bound to the profile
// session that started it and to the OAuth `state` the addon expects.
//
// A flow is registered before the provider page opens and ends exactly once:
// on the matching callback, on timeout, when a new flow of the same addon
// replaces it, when the addon stops or reloads, or when the listener unmounts,
// as on profile lock, sign-out or the profile screens. A callback that does not
// match a waiting flow is dropped without a trace.
//
// The desktop app receives callbacks as `wealthfolio://` deep links. The web
// build receives them in a new browser tab, which cannot reach this one: that
// tab posts the callback to the server, where this window registered a relay
// for the flow before the page opened, and this window polls the relay. The
// relay ends with the flow, whichever way the flow ends.
//
// Callbacks carry an authorization code: neither the callback URL, the code
// nor the state ever appears in an error message or a log line.

import {
  isTauri,
  isWeb,
  pollAddonRedirectFlow,
  registerAddonRedirectFlow,
  releaseAddonRedirectFlow,
} from "@/adapters";

export const ADDON_REDIRECT_FLOW_TIMEOUT_MS = 10 * 60 * 1000;
export const ADDON_REDIRECT_POLL_INTERVAL_MS = 2000;
/** Well within the server's 10 minutes, which a relay waiting on the dialog would outlast. */
export const ADDON_REDIRECT_KEEP_ALIVE_MS = 5 * 60 * 1000;
/** Web page the provider sends the user back to, followed by the addon id. */
export const ADDON_CALLBACK_PAGE_PATH = "/addon-callback";
const MAX_CALLBACK_LENGTH = 4096;
const STATE_PATTERN = /^[A-Za-z0-9._~-]{16,512}$/;
// Exact route only: the addon id rules of `validate_addon_id`, no fragment.
const CALLBACK_PATTERN =
  /^wealthfolio:\/\/addon\/([a-z0-9][a-z0-9._-]{0,63})\/callback(?:\?([^#]*))?$/;
const DELIVERED_PARAMS = ["code", "state", "error", "error_description"] as const;

export interface AddonRedirectResult {
  code?: string;
  state: string;
  error?: string;
  errorDescription?: string;
}

/** Server relay of a web flow, registered before the provider page opens. */
export interface AddonRedirectRelay {
  /** Settles once the server holds the flow; rejects if it could not. */
  readonly ready: Promise<void>;
}

interface Relay extends AddonRedirectRelay {
  flowId: Promise<string>;
  /** Keeps the relay alive until its flow starts, then schedules its polls. */
  timer?: ReturnType<typeof setTimeout>;
  polling: boolean;
  /** The server forgot the flow, or will be told to. */
  released: boolean;
  /** Set once the user confirmed; a poll answer goes to it, whenever sent. */
  flow?: PendingFlow;
}

interface PendingFlow {
  addonId: string;
  state: string;
  scopeId: string;
  result: Promise<AddonRedirectResult>;
  resolve: (result: AddonRedirectResult) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
  relay?: Relay;
}

// "unsupported" on mobile, which receives neither deep links nor web callbacks.
let listener: "unmounted" | "mounted" | "unsupported" = "unmounted";
const flows = new Map<string, PendingFlow>();
// Last registration of each addon still on its way to the server.
const registrations = new Map<string, Promise<string>>();

export function getAddonRedirectUri(addonId: string): string {
  if (isWeb) {
    return `${window.location.origin}${ADDON_CALLBACK_PAGE_PATH}/${addonId}`;
  }
  return `wealthfolio://addon/${addonId}/callback`;
}

/** Validate the OAuth `state` an addon expects back. */
export function normalizeAddonRedirectState(state: unknown): string {
  if (typeof state !== "string" || !STATE_PATTERN.test(state)) {
    throw new Error("Redirect flow state must be 16 to 512 URL-safe characters");
  }
  return state;
}

/** Throws unless a callback can be received now, before asking the user. */
export function assertAddonRedirectFlowsAvailable() {
  if ((!isTauri && !isWeb) || listener === "unsupported") {
    throw new Error("Sign-in redirects are not available in the mobile app");
  }
  if (listener !== "mounted") {
    throw new Error("Sign-in results cannot be received right now");
  }
}

/**
 * On the web build, registers the server relay of a flow. Called before the
 * user confirms, so the page can open straight from the confirming click;
 * hand the relay to `startAddonRedirectFlow`, or to `releaseAddonRedirectRelay`
 * if the flow does not start. Undefined in the desktop app.
 */
export function reserveAddonRedirectRelay(
  addonId: string,
  state: string,
): AddonRedirectRelay | undefined {
  if (!isWeb) {
    return undefined;
  }
  // The server forgets this addon's waiting flow once the new relay registers,
  // even if the user then declines: end it here too, so a poll answer still
  // on its way cannot deliver to it.
  endFlow(addonId, new Error("Another sign-in replaced this one"));
  // Sent once the previous registration of this addon is answered, so an
  // older one, declined while on its way, cannot reach the server last and
  // replace this one.
  const register = () => registerAddonRedirectFlow(addonId, state);
  const previous = registrations.get(addonId);
  const flowId = previous ? previous.then(register, register) : register();
  registrations.set(addonId, flowId);
  const forget = () => {
    if (registrations.get(addonId) === flowId) {
      registrations.delete(addonId);
    }
  };
  void flowId.then(forget, forget);
  // The server's error stays out of the message the addon receives.
  const ready = flowId.then(
    () => undefined,
    () => {
      throw new Error("Sign-in results cannot be received right now");
    },
  );
  void ready.catch(() => undefined);
  const relay: Relay = { flowId, ready, polling: false, released: false };
  keepRelayAlive(relay);
  return relay;
}

// The server forgets a flow nobody polls for 10 minutes, and polling starts
// only once the user confirms: poll now and then while the dialog stays open.
// Starting the flow or releasing the relay replaces or clears this timer.
function keepRelayAlive(relay: Relay) {
  relay.timer = setTimeout(() => {
    if (relay.released) {
      return;
    }
    void pollRelay(relay);
    keepRelayAlive(relay);
  }, ADDON_REDIRECT_KEEP_ALIVE_MS);
}

/** Tells the server to forget a relay. Safe to call more than once. */
export function releaseAddonRedirectRelay(relay: AddonRedirectRelay | undefined) {
  const current = relay as Relay | undefined;
  if (!current || current.released) {
    return;
  }
  current.released = true;
  clearTimeout(current.timer);
  void current.flowId.then(releaseAddonRedirectFlow).catch(() => undefined);
}

function endFlow(addonId: string, error: Error, only?: Promise<AddonRedirectResult>) {
  const flow = flows.get(addonId);
  if (!flow || (only && flow.result !== only)) {
    return;
  }
  flows.delete(addonId);
  clearTimeout(flow.timer);
  releaseAddonRedirectRelay(flow.relay);
  flow.reject(error);
}

function isWaiting(flow: PendingFlow) {
  return flows.get(flow.addonId) === flow;
}

function schedulePoll(flow: PendingFlow, delay = ADDON_REDIRECT_POLL_INTERVAL_MS) {
  const relay = flow.relay;
  if (!relay || relay.released || !isWaiting(flow)) {
    return;
  }
  clearTimeout(relay.timer);
  relay.timer = setTimeout(() => void pollRelay(relay), delay);
}

// The server answers 404 once it no longer holds the flow: it expired, or
// another tab of the same browser session replaced it. Other client errors,
// such as a locked profile, will not improve either. Network errors, timeouts
// and server errors are retried until the flow times out.
function isFinalPollError(error: unknown) {
  const status = (error as { httpStatus?: unknown } | null)?.httpStatus;
  return (
    typeof status === "number" && status >= 400 && status < 500 && status !== 408 && status !== 429
  );
}

// One poll at a time per relay, whether it keeps the relay alive while the
// dialog is open or waits for the callback. Its answer goes to the flow
// started meanwhile, if any: a poll sent just before the user confirmed can
// reach the server after the callback and carry the result.
async function pollRelay(relay: Relay) {
  if (relay.released || relay.polling) {
    return;
  }
  relay.polling = true;
  let status: Awaited<ReturnType<typeof pollAddonRedirectFlow>>;
  try {
    status = await pollAddonRedirectFlow(await relay.flowId);
  } catch (error) {
    relay.polling = false;
    const flow = relay.flow;
    if (!flow || !isWaiting(flow)) {
      return;
    }
    // A relay that was never registered has nothing to poll.
    const unregistered = await relay.ready.then(
      () => false,
      () => true,
    );
    if (unregistered || isFinalPollError(error)) {
      relay.released = true;
      endFlow(flow.addonId, new Error("The sign-in is no longer waiting"), flow.result);
    } else {
      schedulePoll(flow);
    }
    return;
  }
  relay.polling = false;
  const flow = relay.flow;
  if (!flow || !isWaiting(flow)) {
    return;
  }
  if (status.status !== "completed") {
    schedulePoll(flow);
    return;
  }
  // The server handed the result out and forgot the flow.
  relay.released = true;
  const { code, state, error, errorDescription } = status.result;
  // The server already compared the state; keep the local check as on desktop.
  if (typeof state !== "string" || !constantTimeEqual(state, flow.state)) {
    endFlow(flow.addonId, new Error("The sign-in is no longer waiting"), flow.result);
    return;
  }
  settleFlow(flow, {
    state,
    ...(typeof code === "string" && { code }),
    ...(typeof error === "string" && { error }),
    ...(typeof errorDescription === "string" && { errorDescription }),
  });
}

/**
 * Polls every web relay now, as when the tab becomes visible again: browsers
 * slow down timers in background tabs, where this one waits while the user
 * signs in.
 */
export function pollAddonRedirectRelaysNow() {
  for (const flow of flows.values()) {
    if (flow.relay && !flow.relay.polling) {
      clearTimeout(flow.relay.timer);
      void pollRelay(flow.relay);
    }
  }
}

// Consume before delivering, so the flow cannot settle twice.
function settleFlow(flow: PendingFlow, result: AddonRedirectResult) {
  flows.delete(flow.addonId);
  clearTimeout(flow.timer);
  if (flow.relay) {
    clearTimeout(flow.relay.timer);
  }
  flow.resolve(result);
}

/**
 * Register the flow of an addon before its provider page opens, replacing the
 * one it may have left waiting. The returned promise settles exactly once.
 * On the web build, pass the relay reserved for it, which the flow then polls
 * and releases when it ends.
 */
export function startAddonRedirectFlow(
  addonId: string,
  state: string,
  scopeId: string,
  relay?: AddonRedirectRelay,
): Promise<AddonRedirectResult> {
  if (isWeb && !relay) {
    throw new Error("Sign-in results cannot be received right now");
  }
  try {
    assertAddonRedirectFlowsAvailable();
  } catch (error) {
    releaseAddonRedirectRelay(relay);
    throw error;
  }
  // The replaced flow's state is no longer accepted, so a late callback for it
  // is dropped rather than delivered to the new call.
  endFlow(addonId, new Error("Another sign-in replaced this one"));
  let resolve!: PendingFlow["resolve"];
  let reject!: PendingFlow["reject"];
  const result = new Promise<AddonRedirectResult>((onResolve, onReject) => {
    resolve = onResolve;
    reject = onReject;
  });
  const timer = setTimeout(
    () => endFlow(addonId, new Error("The sign-in did not complete in time")),
    ADDON_REDIRECT_FLOW_TIMEOUT_MS,
  );
  const flow: PendingFlow = {
    addonId,
    state,
    scopeId,
    result,
    resolve,
    reject,
    timer,
    ...(relay && { relay: relay as Relay }),
  };
  flows.set(addonId, flow);
  if (flow.relay) {
    flow.relay.flow = flow;
  }
  schedulePoll(flow);
  return result;
}

/**
 * Ends the waiting flow of an addon that stops or reloads. Given the promise
 * of one call, ends that flow only, never a newer one that replaced it.
 */
export function cancelAddonRedirectFlow(addonId: string, only?: Promise<AddonRedirectResult>) {
  endFlow(addonId, new Error("The sign-in was cancelled"), only);
}

export function cancelAllAddonRedirectFlows() {
  for (const addonId of [...flows.keys()]) {
    cancelAddonRedirectFlow(addonId);
  }
}

// Compares every character whatever the first mismatch, so the time taken does
// not reveal how much of a guessed state was right.
function constantTimeEqual(a: string, b: string): boolean {
  if (a.length !== b.length) {
    return false;
  }
  let difference = 0;
  for (let index = 0; index < a.length; index += 1) {
    difference |= a.charCodeAt(index) ^ b.charCodeAt(index);
  }
  return difference === 0;
}

function parseCallback(url: unknown): { addonId: string; params: URLSearchParams } | null {
  if (typeof url !== "string" || url.length > MAX_CALLBACK_LENGTH) {
    return null;
  }
  const match = CALLBACK_PATTERN.exec(url);
  if (!match) {
    return null;
  }
  const params = new URLSearchParams(match[2] ?? "");
  // A repeated parameter is ambiguous: refuse it rather than pick one.
  if (DELIVERED_PARAMS.some((name) => params.getAll(name).length > 1)) {
    return null;
  }
  return { addonId: match[1], params };
}

/**
 * Deliver a callback to the flow that waits for it: same addon, same state,
 * same profile session. Anything else is dropped.
 */
export function deliverAddonRedirectCallback(
  url: unknown,
  isCurrentScope: (scopeId: string) => boolean,
) {
  if (listener !== "mounted") {
    return;
  }
  const callback = parseCallback(url);
  if (!callback) {
    return;
  }
  const flow = flows.get(callback.addonId);
  const state = callback.params.get("state");
  if (!flow || state === null || !constantTimeEqual(state, flow.state)) {
    return;
  }
  if (!isCurrentScope(flow.scopeId)) {
    // Another profile session owns the window now.
    cancelAddonRedirectFlow(flow.addonId);
    return;
  }
  const code = callback.params.get("code");
  const error = callback.params.get("error");
  const errorDescription = callback.params.get("error_description");
  settleFlow(flow, {
    state,
    ...(code !== null && { code }),
    ...(error !== null && { error }),
    ...(errorDescription !== null && { errorDescription }),
  });
}

/**
 * Lets flows start while the listener is mounted, or marks them unsupported on
 * mobile. The returned cleanup refuses new flows again and cancels the waiting
 * ones.
 */
export function mountAddonRedirectListener(supported = true): () => void {
  listener = supported ? "mounted" : "unsupported";
  return () => {
    listener = "unmounted";
    cancelAllAddonRedirectFlows();
  };
}
