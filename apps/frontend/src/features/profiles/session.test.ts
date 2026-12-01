// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
const tokenMocks = vi.hoisted(() => ({
  getRemoteSessionToken: vi.fn(),
  setRemoteSessionToken: vi.fn(),
}));
vi.mock("../remote-mode/remote-session-token", () => ({
  SESSION_TOKEN_RESPONSE_HEADER: "x-wf-session-token",
  getRemoteSessionToken: tokenMocks.getRemoteSessionToken,
  setRemoteSessionToken: tokenMocks.setRemoteSessionToken,
}));
describe("profile request authority", () => {
  beforeEach(() => {
    vi.resetModules();
    tokenMocks.getRemoteSessionToken.mockReset();
    tokenMocks.getRemoteSessionToken.mockResolvedValue(null);
    tokenMocks.setRemoteSessionToken.mockReset();
  });
  it("does not allow an old async operation to acquire a new scope", async () => {
    const session = await import("./session");
    expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    expect(session.profileScope()).toBe("scope-a");
    session.revokeProfileSession();
    expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
  });
  it("keeps the profile admitted during temporary Connect contention", async () => {
    const session = await import("./session");
    const grant = { profileId: "a", scopeId: "scope-a" };
    session.installProfileSession(grant);
    vi.stubGlobal(
      "fetch",
      vi
        .fn()
        .mockResolvedValueOnce(new Response("Connect account change in progress", { status: 503 }))
        .mockResolvedValueOnce(new Response("portfolio"))
        .mockResolvedValueOnce(new Response("Profile locked", { status: 423 })),
    );
    try {
      expect((await session.profileFetch("/api/v1/accounts")).status).toBe(503);
      expect(session.installProfileSession(grant)).toBe(true);
      expect(session.profileScope()).toBe("scope-a");
      expect(await (await session.profileFetch("/api/v1/accounts")).text()).toBe("portfolio");
      await expect(session.profileFetch("/api/v1/accounts")).rejects.toThrow("PROFILE_LOCKED");
      expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
    } finally {
      vi.unstubAllGlobals();
    }
  });
  it("preserves the grant and diagnostic response when runtime startup fails", async () => {
    const session = await import("./session");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    const diagnostic = "PROFILE_STARTUP_FAILED: Missing internal instance ID";
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(diagnostic, { status: 500 })));
    try {
      const response = await session.profileFetch("/api/v1/accounts");
      expect(response.status).toBe(500);
      expect(await response.text()).toBe(diagnostic);
      expect(session.profileScope()).toBe("scope-a");
    } finally {
      vi.unstubAllGlobals();
    }
  });
  it("discards a response that arrives after lock", async () => {
    const session = await import("./session");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    let release!: (response: Response) => void;
    const fetchMock = vi.fn(
      () =>
        new Promise<Response>((resolve) => {
          release = resolve;
        }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const response = session.profileFetch("/api/v1/accounts");
    // profileFetch loads the session token before issuing the request.
    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalled());
    session.revokeProfileSession();
    release(new Response("private"));
    await expect(response).rejects.toThrow("PROFILE_LOCKED");
    vi.unstubAllGlobals();
  });
});

it("does not reload for a stale status response during pending native auth", async () => {
  vi.resetModules();
  const session = await import("./session");
  session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
  session.deferProfileReload(true);
  session.revokeProfileSession();
  expect(session.installProfileSession({ profileId: "a", scopeId: "scope-a" })).toBe(false);
  expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
});

it("reloads for a fresh recovery grant even after revocation, without admitting it in the old document", async () => {
  vi.resetModules();
  const reload = vi.fn();
  vi.doMock("@/lib/reload-application", () => ({
    reloadApplication: reload,
    deferApplicationReload: vi.fn(),
  }));
  const session = await import("./session");
  session.installProfileSession({ profileId: "a", scopeId: "old" });
  session.revokeProfileSession();
  expect(session.installProfileSession({ profileId: "a", scopeId: "new" })).toBe(false);
  expect(reload).toHaveBeenCalledWith({ dashboard: false });
  expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
  vi.doUnmock("@/lib/reload-application");
});
it("routes cross-tab profile changes to the dashboard", async () => {
  vi.resetModules();
  const reload = vi.fn();
  vi.doMock("@/lib/reload-application", () => ({
    reloadApplication: reload,
    deferApplicationReload: vi.fn(),
  }));
  const session = await import("./session");
  session.installProfileSession({ profileId: "a", scopeId: "old" });
  expect(session.installProfileSession({ profileId: "b", scopeId: "new" })).toBe(false);
  expect(reload).toHaveBeenCalledWith({ dashboard: true });
  expect(() => session.profileScope()).toThrow("PROFILE_LOCKED");
  vi.doUnmock("@/lib/reload-application");
});

it("enables legacy preference fallback only with backend legacy metadata", async () => {
  vi.resetModules();
  const session = await import("./session");
  expect(session.usesLegacyPreferences()).toBe(false);
  const grant = { profileId: "adopted", scopeId: "scope" };
  session.installProfileSession(grant, true);
  expect(session.usesLegacyPreferences()).toBe(true);
});

it("routes a proxy sign-in page to auth recovery without revoking the profile, but preserves 524 responses", async () => {
  vi.resetModules();
  const session = await import("./session");
  const { setUnauthorizedHandler } = await import("@/lib/auth-token");
  const unauthorized = vi.fn();
  setUnauthorizedHandler(unauthorized);
  session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
  const fetch = vi
    .fn()
    .mockResolvedValue(
      new Response("<html>Sign in</html>", { headers: { "Content-Type": "text/html" } }),
    );
  vi.stubGlobal("fetch", fetch);
  try {
    await expect(session.profileFetch("/api/v1/accounts")).rejects.toThrow("PROFILE_AUTH_REQUIRED");
    expect(unauthorized).toHaveBeenCalledExactlyOnceWith("signIn");
    expect(session.profileScope()).toBe("scope-a");
    fetch.mockResolvedValue(
      new Response("<html>Timeout</html>", {
        status: 524,
        headers: { "Content-Type": "text/html" },
      }),
    );
    expect((await session.profileFetch("/api/v1/accounts")).status).toBe(524);
    expect(unauthorized).toHaveBeenCalledExactlyOnceWith("signIn");
    expect(session.profileScope()).toBe("scope-a");
  } finally {
    setUnauthorizedHandler(null);
    vi.unstubAllGlobals();
  }
});

describe("profileFetch in Remote Mode", () => {
  beforeEach(() => {
    vi.resetModules();
    tokenMocks.getRemoteSessionToken.mockReset();
    tokenMocks.getRemoteSessionToken.mockResolvedValue(null);
    tokenMocks.setRemoteSessionToken.mockReset();
  });
  it("resolves relative paths against the remote origin and sends the cookie session", async () => {
    const session = await import("./session");
    const remote = await import("../../adapters/web/remote-base-url");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    remote.setRemoteBaseUrl("https://wealth.example.com");
    const fetchMock = vi.fn().mockResolvedValue(new Response("ok"));
    vi.stubGlobal("fetch", fetchMock);
    try {
      const response = await session.profileFetch("/api/v1/accounts");
      expect(response.status).toBe(200);
      expect(fetchMock).toHaveBeenCalledWith(
        "https://wealth.example.com/api/v1/accounts",
        expect.objectContaining({ credentials: "include" }),
      );
    } finally {
      vi.unstubAllGlobals();
      remote.clearRemoteBaseUrl();
    }
  });

  it("keeps same-origin behaviour without a remote base", async () => {
    const session = await import("./session");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    const fetchMock = vi.fn().mockResolvedValue(new Response("ok"));
    vi.stubGlobal("fetch", fetchMock);
    try {
      await session.profileFetch("/api/v1/accounts");
      expect(fetchMock).toHaveBeenCalledWith(
        "/api/v1/accounts",
        expect.objectContaining({ credentials: "same-origin" }),
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("attaches the stored Bearer token and stores a refreshed one", async () => {
    const session = await import("./session");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    const { setRemoteBaseUrl } = await import("../../adapters/web/remote-base-url");
    setRemoteBaseUrl("https://server.example");
    tokenMocks.getRemoteSessionToken.mockResolvedValue("tok-old");
    const fetchMock = vi
      .fn()
      .mockResolvedValue(new Response("ok", { headers: { "x-wf-session-token": "tok-new" } }));
    vi.stubGlobal("fetch", fetchMock);
    try {
      const response = await session.profileFetch("/api/v1/accounts");
      expect(response.status).toBe(200);
      const headers = fetchMock.mock.calls[0][1].headers as Headers;
      expect(headers.get("Authorization")).toBe("Bearer tok-old");
      expect(tokenMocks.setRemoteSessionToken).toHaveBeenCalledWith("tok-new", {
        origin: "https://server.example",
        previousToken: "tok-old",
      });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("does not attach a saved Bearer token to a different origin", async () => {
    const session = await import("./session");
    const { setRemoteBaseUrl } = await import("../../adapters/web/remote-base-url");
    setRemoteBaseUrl("https://server.example");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    const fetchMock = vi.fn().mockResolvedValue(new Response("ok"));
    vi.stubGlobal("fetch", fetchMock);

    try {
      await session.profileFetch("https://other.example/api/v1/accounts");
      const headers = fetchMock.mock.calls[0][1].headers as Headers;
      expect(headers.get("Authorization")).toBeNull();
      expect(tokenMocks.getRemoteSessionToken).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("sends no Authorization header without a stored token", async () => {
    const session = await import("./session");
    session.installProfileSession({ profileId: "a", scopeId: "scope-a" });
    const fetchMock = vi.fn().mockResolvedValue(new Response("ok"));
    vi.stubGlobal("fetch", fetchMock);
    try {
      await session.profileFetch("/api/v1/accounts");
      const headers = fetchMock.mock.calls[0][1].headers as Headers;
      expect(headers.get("Authorization")).toBeNull();
      expect(tokenMocks.setRemoteSessionToken).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
