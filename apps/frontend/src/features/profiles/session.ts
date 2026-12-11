import { classifyAuthResponse, notifyUnauthorized } from "@/lib/auth-token";
import { deferApplicationReload, reloadApplication } from "@/lib/reload-application";
import {
  fetchCredentials,
  getRemoteBaseUrl,
  resolveApiUrlForFetch,
} from "../../adapters/web/remote-base-url";
import {
  SESSION_TOKEN_RESPONSE_HEADER,
  getRemoteSessionToken,
  setRemoteSessionToken,
} from "../remote-mode/remote-session-token";

// Immutable for the lifetime of a financial application load. Old async work
// must never acquire a subsequently selected profile's authority.
export interface ProfileSession {
  profileId: string;
  scopeId: string;
}
let admitted: Readonly<ProfileSession & { isLegacy: boolean }> | undefined;
let revoked = false;
let deferReload = false;
export function deferProfileReload(value: boolean) {
  deferReload = value;
  deferApplicationReload(value);
}
export function installProfileSession(session: ProfileSession, isLegacy = false) {
  if (deferReload) return false;
  if ((admitted && admitted.scopeId !== session.scopeId) || (revoked && !admitted)) {
    revokeProfileSession();
    reloadApplication({ dashboard: !!admitted && admitted.profileId !== session.profileId });
    return false;
  }
  if (revoked) return false;
  admitted = Object.freeze({ ...session, isLegacy });
  return true;
}
export function hasProfileSession(): boolean {
  return admitted !== undefined && !revoked;
}
export function profileScope(): string {
  if (!admitted || revoked) throw new Error("PROFILE_LOCKED");
  return admitted.scopeId;
}
export function revokeProfileSession() {
  if (revoked) return;
  revoked = true;
  window.dispatchEvent(new Event("wealthfolio:profile-locked"));
}
export function profileHeaders(): Record<string, string> {
  return { "x-wf-profile-scope": profileScope() };
}

export async function profileFetch(
  input: RequestInfo | URL,
  init: RequestInit = {},
): Promise<Response> {
  const headers = new Headers(init.headers);
  headers.set("x-wf-profile-scope", profileScope());
  // In the Tauri shell the cookie does not survive WebKit, so attach the
  // stored Bearer token when one exists. Plain browsers have no token and
  // keep the cookie session.
  const origin = getRemoteBaseUrl();
  const url = resolveApiUrlForFetch(input);
  const requestUrl = url instanceof Request ? url.url : url;
  const sessionToken =
    origin && new URL(requestUrl, origin).origin === origin ? await getRemoteSessionToken() : null;
  if (sessionToken) {
    headers.set("Authorization", `Bearer ${sessionToken}`);
  }
  // In Remote Mode, relative API paths resolve against the configured server
  // origin and the server's HttpOnly cookie session is sent cross-origin.
  // Same-origin builds keep the input and credentials exactly as before.
  // The remote base is authoritative for credentials: a call site that
  // hardcodes "same-origin" must not silently drop the server session.
  const response = await fetch(url, {
    ...init,
    headers,
    credentials: getRemoteBaseUrl() ? "include" : (init.credentials ?? fetchCredentials()),
  });
  // A sliding refresh returns the new token in a response header (CORS
  // exposes it); keep the cached token current. Absent on cookie sessions
  // and on servers without the token endpoint. Guarded: callers may stub
  // a partial response without headers, and that must not mask the error
  // handling below.
  const refreshed = response.headers?.get(SESSION_TOKEN_RESPONSE_HEADER);
  if (refreshed) {
    void setRemoteSessionToken(refreshed, { origin, previousToken: sessionToken });
  }
  if (classifyAuthResponse(response) === "signIn") {
    notifyUnauthorized("signIn");
    throw new Error("PROFILE_AUTH_REQUIRED");
  }
  if (response.status === 423) revokeProfileSession();
  profileScope();
  return response;
}

export function usesLegacyPreferences(): boolean {
  return admitted?.isLegacy === true;
}

export function selectedProfileId(): string | undefined {
  return admitted?.profileId;
}

export function matchesProfileScope(scope: string): boolean {
  return !revoked && admitted?.scopeId === scope;
}
