/**
 * Runtime CSP narrowing for Remote Mode.
 *
 * The Remote Mode build's static CSP must allow any `http:`/`https:`
 * origin for `connect-src` — the server origin is user-configured and
 * unknown at build time. Once the gate knows the configured origin, this
 * installs a second, narrower policy as a `<meta>` element. Policies
 * intersect, so the effective `connect-src` is the static origins plus
 * the configured server origin, and nothing else.
 *
 * Verified in Chromium (headless shell, 2026-12-01): a script-inserted
 * `<meta http-equiv="Content-Security-Policy">` governs fetches made
 * after the insertion — a `data:` fetch that succeeded with no policy
 * was rejected once the meta was in place. Two limits to know:
 *
 * - It only governs content after the insertion. The gate installs it
 *   before any API fetch runs, but a script that runs before the gate
 *   (for example a content script injected at document start) is not
 *   contained by it. This is a second layer, not the whole defence.
 * - WebKit (the macOS shell) still needs a live-shell confirmation;
 *   the meta mechanism is the same HTML-spec behaviour, but it has not
 *   been exercised in the real shell on this box.
 */

// The origins the static strict CSP already allows for `connect-src`.
// Kept so Connect auth (which the shell still reaches via its client)
// keeps working; the user-configured server origin is appended and
// nothing else is added.
const STATIC_CONNECT_SOURCES = [
  "'self'",
  "ipc:",
  "http://ipc.localhost",
  "https://wealthfolio.app",
  "https://auth.wealthfolio.app",
  "https://connect.wealthfolio.app",
  "https://connect-staging.wealthfolio.app",
];

const META_ATTRIBUTE = "data-remote-mode-csp";

/**
 * Narrow `connect-src` to the static origins plus `baseUrl` (a validated
 * bare origin from the stored config or the setup probe). Replaces any
 * previous install so repeated calls never stack policies. Disconnect
 * needs no removal: it reloads the document, which drops the meta, so the
 * setup screen can probe a different origin afterwards.
 */
export function installRemoteModeCsp(baseUrl: string): void {
  if (typeof document === "undefined") return;
  document.head
    .querySelector(`meta[${META_ATTRIBUTE}]`)
    ?.remove();
  const meta = document.createElement("meta");
  meta.setAttribute(META_ATTRIBUTE, "");
  meta.httpEquiv = "Content-Security-Policy";
  meta.content = `connect-src ${[...STATIC_CONNECT_SOURCES, baseUrl].join(" ")}`;
  document.head.appendChild(meta);
}
