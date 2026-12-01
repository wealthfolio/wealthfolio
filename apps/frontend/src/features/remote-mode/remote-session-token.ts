// Remote Mode session token (Bearer JWT) for a web build bundled in the
// Tauri shell.
//
// WebKit drops cross-site cookies even with `SameSite=None; Secure`, so the
// shell authenticates with this token instead of the cookie. The token lives
// in the Tauri secure store (OS keychain / credential manager / Android
// keystore) via the `get/set/clear_remote_mode_session_token` Tauri commands
// — never in localStorage, sessionStorage, or the database. Plain browsers
// never have the token (no Tauri shell) and keep the cookie session.
//
// The token is cached in memory after the first load so every adapter call
// does not round-trip to the keychain; `set`/`clear` keep the cache and the
// store in sync. A sliding refresh from the server replaces the cached token
// (see `profileFetch` in `features/profiles/session.ts`).

import { invoke } from "@tauri-apps/api/core";
import { isTauriShell } from "./remote-mode-config";

/** Response header carrying a refreshed session token. */
export const SESSION_TOKEN_RESPONSE_HEADER = "x-wf-session-token";
/** Login request header asking the server for the token in the body. */
export const TOKEN_SESSION_REQUEST_HEADER = "x-wf-token-session";

let cached: string | null | undefined;
let loading: Promise<string | null> | null = null;
let loadGeneration = 0;

async function loadFromStore(): Promise<string | null> {
  if (!isTauriShell()) return null;
  try {
    const raw = await invoke<string | null>("get_remote_mode_session_token");
    return typeof raw === "string" && raw ? raw : null;
  } catch {
    return null;
  }
}

/** The stored session token, or null when there is no session. */
export function getRemoteSessionToken(): Promise<string | null> {
  if (cached !== undefined) return Promise.resolve(cached);
  if (!loading) {
    const generation = ++loadGeneration;
    loading = loadFromStore().then((token) => {
      // A set/clear that landed while loading supersedes this result.
      if (generation === loadGeneration) cached = token;
      return token;
    });
  }
  return loading;
}

/** Persist a freshly issued (or refreshed) token. */
export async function setRemoteSessionToken(token: string): Promise<void> {
  loadGeneration++;
  loading = null;
  cached = token;
  if (!isTauriShell()) return;
  try {
    await invoke("set_remote_mode_session_token", { token });
  } catch {
    // The in-memory token still authenticates this launch; the next launch
    // falls back to the login screen.
  }
}

/** Forget the token (logout / session expired), in memory and in the store. */
export async function clearRemoteSessionToken(): Promise<void> {
  loadGeneration++;
  loading = null;
  cached = null;
  if (!isTauriShell()) return;
  try {
    await invoke("clear_remote_mode_session_token");
  } catch {
    // A stale store entry is harmless: it is rejected with 401 on the next
    // launch and cleared again by the session handler.
  }
}
