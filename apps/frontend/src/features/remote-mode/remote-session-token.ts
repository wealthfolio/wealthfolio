// The bundled shell stores the Bearer session in its native secure store.
import { invoke } from "@tauri-apps/api/core";
import { getRemoteBaseUrl } from "../../adapters/web/remote-base-url";
import { isTauriShell } from "./remote-mode-config";

export const SESSION_TOKEN_RESPONSE_HEADER = "x-wf-session-token";
export const TOKEN_SESSION_REQUEST_HEADER = "x-wf-token-session";

interface StoredSession {
  origin: string;
  token: string;
}

let cached: StoredSession | null | undefined;
let loading: Promise<void> | null = null;
let generation = 0;
let writes = Promise.resolve();

function queueWrite(write: () => Promise<void>): Promise<void> {
  const next = writes.then(write);
  writes = next.catch(() => undefined);
  return next;
}

export async function getRemoteSessionToken(): Promise<string | null> {
  const origin = getRemoteBaseUrl();
  if (!origin || !isTauriShell()) return null;

  if (cached === undefined) {
    const loadingGeneration = generation;
    loading ??= invoke<string | null>("get_remote_mode_session_token")
      .then((raw) => {
        const session = raw ? (JSON.parse(raw) as Partial<StoredSession> | null) : null;
        return session?.origin === origin && typeof session.token === "string" && session.token
          ? { origin, token: session.token }
          : null;
      })
      .then((session) => {
        if (loadingGeneration === generation) cached = session;
      })
      .catch(() => {
        // A transient native-store failure (e.g. keychain rejection) must
        // not be cached as "no session": leave the cache empty and drop the
        // in-flight load so the next call retries the read.
        loading = null;
      });
    await loading;
  }

  return cached?.origin === origin && origin === getRemoteBaseUrl() ? cached.token : null;
}

export function remoteSessionGeneration(): number {
  return generation;
}

/**
 * Whether the stored session token is known present, known absent, or
 * still unknown because a native-store read failed or was superseded by a
 * newer write. Callers use this to tell "no session" apart from "could
 * not read the session yet": a 401 on a probe that never carried a token
 * proves nothing about a session that may still be stored, and wiping the
 * stored token on it logs a valid session out.
 */
export function remoteSessionTokenState(): "present" | "unknown" | "absent" {
  if (cached === undefined) return "unknown";
  return cached === null ? "absent" : "present";
}

export function setRemoteSessionToken(
  token: string,
  request?: { origin: string | null } & ({ previousToken: string | null } | { generation: number }),
): Promise<void> {
  const origin = getRemoteBaseUrl();
  if (!origin || !isTauriShell()) return Promise.resolve();
  if (
    request &&
    (request.origin !== origin ||
      ("generation" in request
        ? request.generation !== generation
        : !request.previousToken || cached?.token !== request.previousToken))
  ) {
    return Promise.resolve();
  }

  ++generation;
  const session = { origin, token };
  cached = session;
  return queueWrite(() =>
    invoke("set_remote_mode_session_token", { token: JSON.stringify(session) }),
  ).catch((error: unknown) => {
    if (request && "previousToken" in request) return;
    if (cached === session) cached = null;
    throw error;
  });
}

export function clearRemoteSessionToken(): Promise<void> {
  ++generation;
  cached = null;
  loading = null;
  return isTauriShell()
    ? queueWrite(() => invoke("clear_remote_mode_session_token"))
    : Promise.resolve();
}
