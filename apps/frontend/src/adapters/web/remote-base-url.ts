// Remote Mode: configurable API base URL for the web adapter.
//
// The web adapter normally talks to its own origin with relative `/api/v1/...`
// URLs. In Remote Mode the same adapter runs inside the Tauri shell and must
// talk to a configured server origin instead. This module holds that origin
// (in memory only — persistence lives in the Tauri secure store, see
// `features/remote-mode/remote-mode-config.ts`) plus the helpers that resolve
// relative API paths against it.
//
// When no remote base is set, every helper returns its input unchanged and
// fetch keeps `credentials: "same-origin"`: exactly today's same-origin
// behaviour. Nothing here imports the session or adapter core, so the profile
// layer can use it without an import cycle.

let remoteBaseUrl: string | null = null;

/** The configured remote server origin, or null when running same-origin. */
export function getRemoteBaseUrl(): string | null {
  return remoteBaseUrl;
}

/** True once a remote server origin has been set for this load. */
export function isRemoteMode(): boolean {
  return remoteBaseUrl !== null;
}

/**
 * Point the web adapter at a remote server origin. Pass null to go back to
 * same-origin behaviour. The value must already be normalized (see
 * `normalizeRemoteBaseUrl`); anything invalid is ignored.
 */
export function setRemoteBaseUrl(url: string | null): void {
  if (url === null) {
    remoteBaseUrl = null;
    return;
  }
  const normalized = normalizeRemoteBaseUrl(url);
  // The stored-config path bypasses the setup form's public-HTTP check, so
  // enforce it here too: a stored public http:// origin must never silently
  // become the adapter target.
  remoteBaseUrl = normalized.ok && !isPublicHttpUrl(normalized.url) ? normalized.url : null;
}

/** Drop the remote origin; subsequent calls are same-origin again. */
export function clearRemoteBaseUrl(): void {
  remoteBaseUrl = null;
}

/**
 * Resolve an API path against the remote origin when one is set. Absolute
 * URLs pass through untouched, so callers that already built one keep working.
 */
export function resolveApiUrl(path: string): string {
  if (!remoteBaseUrl) return path;
  if (/^https?:\/\//i.test(path)) return path;
  return `${remoteBaseUrl}${path.startsWith("/") ? path : `/${path}`}`;
}

/**
 * Resolve a `fetch` input against the remote origin when one is set.
 * `Request` objects carry their own URL, so only string and `URL` inputs are
 * rewritten; anything else passes through unchanged.
 */
export function resolveApiUrlForFetch(input: RequestInfo | URL): RequestInfo | URL {
  if (!remoteBaseUrl) return input;
  if (typeof input === "string") return resolveApiUrl(input);
  if (input instanceof URL) return input.toString();
  return input;
}

/**
 * The `credentials` mode for API fetches: cross-origin requests to the remote
 * server must send the server's HttpOnly cookie session (`include`); same-
 * origin requests keep today's `same-origin`.
 */
export function fetchCredentials(): RequestCredentials {
  return remoteBaseUrl ? "include" : "same-origin";
}

export type NormalizedRemoteBaseUrl = { ok: true; url: string } | { ok: false; error: string };

/**
 * Normalize user-entered server input to a bare origin (`https://host[:port]`).
 * A missing scheme defaults to `https://`. Paths, queries, fragments, and
 * embedded credentials are rejected: the server serves `/api/v1` at its root,
 * and a URL with credentials must never be persisted or sent.
 */
export function normalizeRemoteBaseUrl(input: string): NormalizedRemoteBaseUrl {
  const trimmed = input.trim();
  if (!trimmed) return { ok: false, error: "Enter a server URL." };
  const withScheme = /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed) ? trimmed : `https://${trimmed}`;
  let parsed: URL;
  try {
    parsed = new URL(withScheme);
  } catch {
    return { ok: false, error: "That URL could not be understood." };
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return { ok: false, error: "Use an http:// or https:// server URL." };
  }
  if (parsed.username || parsed.password) {
    return { ok: false, error: "Do not put a username or password in the server URL." };
  }
  if (parsed.search || parsed.hash) {
    return { ok: false, error: "Use just the server address, without a path or query." };
  }
  if (parsed.pathname !== "/" && parsed.pathname !== "") {
    return { ok: false, error: "Use just the server address, without a path." };
  }
  return { ok: true, url: parsed.origin };
}

function parseIpv4(hostname: string): [number, number, number, number] | null {
  const parts = hostname.split(".");
  if (parts.length !== 4) return null;
  const octets: number[] = [];
  for (const part of parts) {
    if (!/^\d+$/.test(part)) return null;
    const value = Number(part);
    if (value < 0 || value > 255) return null;
    octets.push(value);
  }
  return octets as [number, number, number, number];
}

/**
 * True for loopback and private-network hostnames, where plain `http:` is
 * tolerated (with an explicit confirm) instead of requiring `https:`.
 * Ranges: 127.0.0.0/8, ::1, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16.
 */
export function isLoopbackOrLanHostname(hostname: string): boolean {
  // URL.hostname keeps the brackets on IPv6 literals ("[::1]").
  let host = hostname.toLowerCase();
  if (host.startsWith("[") && host.endsWith("]")) host = host.slice(1, -1);
  if (host === "localhost" || host.endsWith(".localhost")) return true;
  if (host === "::1") return true;
  const ipv4 = parseIpv4(host);
  if (!ipv4) return false;
  const [a, b] = ipv4;
  if (a === 127) return true; // 127.0.0.0/8
  if (a === 10) return true; // 10.0.0.0/8
  if (a === 172 && b >= 16 && b <= 31) return true; // 172.16.0.0/12
  if (a === 192 && b === 168) return true; // 192.168.0.0/16
  return false;
}

/**
 * True when the origin is plain `http:` on a loopback/LAN host: usable, but
 * only after the user explicitly confirms the insecure connection.
 */
export function requiresInsecureOriginConfirm(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  return parsed.protocol === "http:" && isLoopbackOrLanHostname(parsed.hostname);
}

/** True when the origin is plain `http:` on a public host: never allowed. */
export function isPublicHttpUrl(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  return parsed.protocol === "http:" && !isLoopbackOrLanHostname(parsed.hostname);
}

export interface RemoteServerProbe {
  /** Whether the server requires a password login. */
  requiresPassword: boolean;
  /** Whether the server offers OIDC login. */
  oidcEnabled: boolean;
}

/** Per-probe budget. Each probe fetch gets its own timeout: the previous
 * single `AbortSignal.timeout` was shared, so a slow healthz could leave
 * auth/status with ~nothing left. */
const PROBE_TIMEOUT_MS = 10_000;

/**
 * A signal for one probe fetch: the caller's signal (if any) for
 * cancellation plus a fresh timeout. Built with an AbortController instead
 * of `AbortSignal.any`, which is newer than some supported browser runtimes
 * (same pattern as the backup export in `adapters/web/settings.ts`).
 */
function probeSignal(caller?: AbortSignal): { signal: AbortSignal; cleanup: () => void } {
  if (!caller) {
    return { signal: AbortSignal.timeout(PROBE_TIMEOUT_MS), cleanup: () => undefined };
  }
  const controller = new AbortController();
  const cancel = () => controller.abort(caller.reason);
  caller.addEventListener("abort", cancel, { once: true });
  if (caller.aborted) cancel();
  const timer = setTimeout(
    () => controller.abort(new DOMException("Server probe timed out", "TimeoutError")),
    PROBE_TIMEOUT_MS,
  );
  const cleanup = () => {
    clearTimeout(timer);
    caller.removeEventListener("abort", cancel);
  };
  return { signal: controller.signal, cleanup };
}

/**
 * Validate a candidate server origin before it is stored: `GET /healthz`
 * must answer, then `GET /auth/status` must return the Wealthfolio auth
 * shape (`requiresPassword` / `oidcEnabled` booleans). Anything else is
 * rejected as "not a Wealthfolio server". Probes send no credentials, so no
 * session cookie is offered to an unvalidated origin.
 */
export async function validateRemoteServer(
  baseUrl: string,
  signal?: AbortSignal,
): Promise<RemoteServerProbe> {
  let health: Response;
  const healthProbe = probeSignal(signal);
  try {
    health = await fetch(`${baseUrl}/api/v1/healthz`, {
      credentials: "omit",
      // Never follow a redirect: the probe must answer from this origin
      // itself, not from wherever a redirect points.
      redirect: "manual",
      signal: healthProbe.signal,
    });
  } catch {
    throw new Error("Could not reach that server. Check the address and your connection.");
  } finally {
    healthProbe.cleanup();
  }
  if (!health.ok) {
    throw new Error("That server did not answer as a Wealthfolio server.");
  }
  let status: Response;
  const statusProbe = probeSignal(signal);
  try {
    status = await fetch(`${baseUrl}/api/v1/auth/status`, {
      credentials: "omit",
      redirect: "manual",
      signal: statusProbe.signal,
    });
  } catch {
    throw new Error("Could not reach that server. Check the address and your connection.");
  } finally {
    statusProbe.cleanup();
  }
  if (!status.ok) {
    throw new Error("That server did not answer as a Wealthfolio server.");
  }
  let data: unknown;
  try {
    data = (await status.json()) as unknown;
  } catch {
    throw new Error("That server did not answer as a Wealthfolio server.");
  }
  if (
    !data ||
    typeof data !== "object" ||
    !("requiresPassword" in data) ||
    typeof data.requiresPassword !== "boolean" ||
    !("oidcEnabled" in data) ||
    typeof data.oidcEnabled !== "boolean"
  ) {
    throw new Error("That server did not answer as a Wealthfolio server.");
  }
  return {
    requiresPassword: data.requiresPassword,
    oidcEnabled: data.oidcEnabled,
  };
}
