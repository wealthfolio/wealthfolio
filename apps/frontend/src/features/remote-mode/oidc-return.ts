import { invoke } from "@tauri-apps/api/core";
import { getRemoteBaseUrl } from "../../adapters/web/remote-base-url";
import { setRemoteSessionToken } from "./remote-session-token";

interface OidcAttempt {
  origin: string;
  verifier: string;
  challenge: string;
  expiresAt: number;
  exchanging: boolean;
}

let pending: OidcAttempt | null = null;

export function cancelRemoteOidc(): void {
  pending = null;
}

export async function startRemoteOidc(): Promise<void> {
  const origin = getRemoteBaseUrl();
  if (!origin) throw new Error("No remote server is configured.");

  const [verifier, challenge] = await invoke<[string, string]>("create_remote_mode_oidc_proof");
  if (origin !== getRemoteBaseUrl()) throw new Error("The remote server changed.");
  const attempt = {
    origin,
    verifier,
    challenge,
    expiresAt: Date.now() + 5 * 60_000,
    exchanging: false,
  };
  pending = attempt;

  try {
    const url = new URL("/api/v1/auth/oidc/login", origin);
    url.search = new URLSearchParams({
      token_session: "1",
      handoff_challenge: challenge,
    }).toString();
    await invoke("open_external_url", { url: url.href });
  } catch (error) {
    if (pending === attempt) cancelRemoteOidc();
    throw error;
  }
}

export type OidcReturn = { state: string } & ({ code: string } | { error: string });

export function parseOidcReturnUrl(raw: string): OidcReturn | null {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    return null;
  }
  if (url.protocol !== "wealthfolio:") return null;
  const target = url.hostname || url.pathname.replace(/^\//, "");
  if (target !== "oidc-callback") return null;

  const state = url.searchParams.get("state");
  if (!state) return null;
  const code = url.searchParams.get("code");
  if (code) return { state, code };
  const error = url.searchParams.get("error");
  return error ? { state, error } : null;
}

export async function finishRemoteOidc(
  callback: OidcReturn,
): Promise<{ signedIn: true } | { error: string } | null> {
  const attempt = pending;
  if (
    !attempt ||
    attempt.exchanging ||
    attempt.challenge !== callback.state ||
    attempt.origin !== getRemoteBaseUrl() ||
    attempt.expiresAt <= Date.now()
  ) {
    return null;
  }

  if ("error" in callback) {
    cancelRemoteOidc();
    return { error: callback.error };
  }

  attempt.exchanging = true;
  try {
    const response = await fetch(`${attempt.origin}/api/v1/auth/oidc/code`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code: callback.code, verifier: attempt.verifier }),
      credentials: "omit",
      redirect: "error",
      signal: AbortSignal.timeout(10_000),
    });
    if (!response.ok) throw new Error("The server rejected the sign-in code.");
    const body: unknown = await response.json();
    if (
      !body ||
      typeof body !== "object" ||
      !("token" in body) ||
      typeof body.token !== "string" ||
      !body.token
    ) {
      throw new Error("The server did not return a session.");
    }
    if (pending !== attempt || attempt.origin !== getRemoteBaseUrl()) return null;
    await setRemoteSessionToken(body.token);
    return pending === attempt ? { signedIn: true } : null;
  } catch {
    return pending === attempt ? { error: "oidc_exchange_failed" } : null;
  } finally {
    if (pending === attempt) cancelRemoteOidc();
  }
}
