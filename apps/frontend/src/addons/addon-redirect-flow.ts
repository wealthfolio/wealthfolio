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
// Callbacks carry an authorization code: neither the callback URL, the code
// nor the state ever appears in an error message or a log line.

import { isTauri } from "@/adapters";

export const ADDON_REDIRECT_FLOW_TIMEOUT_MS = 10 * 60 * 1000;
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

interface PendingFlow {
  addonId: string;
  state: string;
  scopeId: string;
  result: Promise<AddonRedirectResult>;
  resolve: (result: AddonRedirectResult) => void;
  reject: (error: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

// "unsupported" on web and mobile, which receive no `wealthfolio://` deep links.
let listener: "unmounted" | "mounted" | "unsupported" = "unmounted";
const flows = new Map<string, PendingFlow>();

export function getAddonRedirectUri(addonId: string): string {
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
  if (!isTauri || listener === "unsupported") {
    throw new Error("Sign-in redirects are available only in the desktop app");
  }
  if (listener !== "mounted") {
    throw new Error("Sign-in results cannot be received right now");
  }
}

function endFlow(addonId: string, error: Error, only?: Promise<AddonRedirectResult>) {
  const flow = flows.get(addonId);
  if (!flow || (only && flow.result !== only)) {
    return;
  }
  flows.delete(addonId);
  clearTimeout(flow.timer);
  flow.reject(error);
}

/**
 * Register the flow of an addon before its provider page opens, replacing the
 * one it may have left waiting. The returned promise settles exactly once.
 */
export function startAddonRedirectFlow(
  addonId: string,
  state: string,
  scopeId: string,
): Promise<AddonRedirectResult> {
  assertAddonRedirectFlowsAvailable();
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
  flows.set(addonId, { addonId, state, scopeId, result, resolve, reject, timer });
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
  // Consume before delivering, so the flow cannot settle twice.
  flows.delete(flow.addonId);
  clearTimeout(flow.timer);
  const code = callback.params.get("code");
  const error = callback.params.get("error");
  const errorDescription = callback.params.get("error_description");
  flow.resolve({
    state,
    ...(code !== null && { code }),
    ...(error !== null && { error }),
    ...(errorDescription !== null && { errorDescription }),
  });
}

/**
 * Lets flows start while the listener is mounted, or marks them unsupported on
 * web and mobile. The returned cleanup refuses new flows again and cancels the
 * waiting ones.
 */
export function mountAddonRedirectListener(supported = true): () => void {
  listener = supported ? "mounted" : "unsupported";
  return () => {
    listener = "unmounted";
    cancelAllAddonRedirectFlows();
  };
}
