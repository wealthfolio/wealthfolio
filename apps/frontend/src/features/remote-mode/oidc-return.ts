// OIDC return for Remote Mode.
//
// After the server's callback mints the session, a token-session client is
// sent to the app's deep link with a one-time code
// (`wealthfolio://oidc-callback?code=...`) instead of landing on the server
// origin, where the WebView has no Tauri IPC and the cookie does not survive.
// The gate exchanges the code for the Bearer <redacted> and stores it in the
// secure store, then reloads so the auth provider re-checks `/auth/me`.
//
// The code is single-use and short-lived (120s server-side); an unknown,
// replayed, or expired code is a plain 401, and the login screen is the
// fallback. An error return (`?error=...`) is routed back through the
// bundle's `/?oidc_error=` path, which the auth provider already surfaces.

import { getRemoteBaseUrl } from "../../adapters/web/remote-base-url";
import { getRemoteSessionToken, setRemoteSessionToken } from "./remote-session-token";

/** Deep-link host the server redirects a token-session OIDC return to. */
export const OIDC_CALLBACK_HOST = "oidc-callback";

export type OidcReturn = { code: string } | { error: string } | null;

/** Parse a deep-link URL for an OIDC return; null when it is not one. */
export function parseOidcReturnUrl(raw: string): OidcReturn {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return null;
  }
  if (url.protocol !== "wealthfolio:") return null;
  // `wealthfolio://oidc-callback?...` parses with the host set; a bare
  // `wealthfolio:oidc-callback?...` lands in the pathname instead.
  const target = url.hostname || url.pathname.replace(/^\//, "");
  if (target !== OIDC_CALLBACK_HOST) return null;
  const code = url.searchParams.get("code");
  if (code) return { code };
  const error = url.searchParams.get("error");
  if (error) return { error };
  return null;
}

/** Exchange a one-time code for the session token and store it. */
export async function exchangeOidcCode(code: string): Promise<void> {
  const baseUrl = getRemoteBaseUrl();
  if (!baseUrl) throw new Error("No remote server is configured.");
  const response = await fetch(`${baseUrl}/api/v1/auth/oidc/code`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ code }),
    credentials: "omit",
  });
  if (!response.ok) {
    throw new Error("The sign-in code was rejected or expired. Try signing in again.");
  }
  let body: unknown;
  try {
    body = (await response.json()) as unknown;
  } catch {
    throw new Error("The server did not answer the sign-in code. Try signing in again.");
  }
  const token =
    body && typeof body === "object" && "token" in body
      ? (body as { token: unknown }).token
      : null;
  if (typeof token !== "string" || !token) {
    throw new Error("The server did not return a session for the sign-in code.");
  }
  await setRemoteSessionToken(token);
}

/**
 * True when a session token is already stored. A reload after an exchange
 * replays the launch URL; the stored token means the code is already spent
 * and must not be exchanged again.
 */
export async function hasStoredSessionToken(): Promise<boolean> {
  return (await getRemoteSessionToken()) !== null;
}
