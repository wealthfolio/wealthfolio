// Host-side checks for `navigation.openExternal`. An addon may only open pages
// on network hosts the user approved. Unlike the network broker, the browser
// resolves the host name itself, so names that resolve to private addresses
// are not refused here. Errors never include the URL or host: query strings
// can carry tokens and the message ends up in the host log.

const MAX_EXTERNAL_URL_LENGTH = 4096;

// Exact hosts only, normalized like `host_matches_allowed` in
// crates/core/src/addons/network.rs. Unlike the broker, wildcard entries are
// ignored: on a domain where anyone can publish a page (`*.github.io`), an
// opened page runs in the browser and can forward its URL anywhere.
function hostMatchesAllowed(host: string, allowed: string): boolean {
  const normalized = allowed.trim().replace(/\.+$/, "").toLowerCase();
  return !normalized.startsWith("*.") && host === normalized;
}

// Mirrors the name checks of `is_blocked_host` in the network broker, and
// refuses every IP literal rather than classifying address ranges.
function isLocalOrIpHost(host: string): boolean {
  return (
    host === "localhost" ||
    host === "ip6-localhost" ||
    host === "ip6-loopback" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host.startsWith("[") ||
    /^\d+\.\d+\.\d+\.\d+$/.test(host)
  );
}

/**
 * Validate a URL an addon asked to open and return its normalized form.
 * Throws when the URL is not an absolute HTTPS URL on an approved host.
 */
export function normalizeAddonExternalUrl(url: unknown, approvedHosts: readonly string[]): string {
  if (typeof url !== "string" || url.length > MAX_EXTERNAL_URL_LENGTH) {
    throw new Error(
      `Addon external URL must be a string of at most ${MAX_EXTERNAL_URL_LENGTH} characters`,
    );
  }

  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error("Addon external URL must be an absolute URL");
  }

  if (parsed.protocol !== "https:") {
    throw new Error("Addon external URLs must use HTTPS");
  }
  if (parsed.username !== "" || parsed.password !== "") {
    throw new Error("Addon external URLs cannot include credentials");
  }

  const host = parsed.hostname.toLowerCase();
  if (host === "" || isLocalOrIpHost(host)) {
    throw new Error("Addon external URL host is not allowed");
  }
  if (!approvedHosts.some((allowed) => hostMatchesAllowed(host, allowed))) {
    throw new Error("Addon external URL host is not an approved network host");
  }

  const normalizedUrl = parsed.href;
  if (normalizedUrl.length > MAX_EXTERNAL_URL_LENGTH) {
    throw new Error(
      `Addon external URL must be a string of at most ${MAX_EXTERNAL_URL_LENGTH} characters`,
    );
  }
  return normalizedUrl;
}
