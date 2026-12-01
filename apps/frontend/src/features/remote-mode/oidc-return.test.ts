import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  baseUrl: "https://server.example" as string | null,
  storedToken: null as string | null,
  setToken: vi.fn(),
}));

vi.mock("../../adapters/web/remote-base-url", () => ({
  getRemoteBaseUrl: () => mocks.baseUrl,
}));
vi.mock("./remote-session-token", () => ({
  getRemoteSessionToken: () => Promise.resolve(mocks.storedToken),
  setRemoteSessionToken: (token: string) => {
    mocks.setToken(token);
    return Promise.resolve();
  },
}));

import { exchangeOidcCode, hasStoredSessionToken, parseOidcReturnUrl } from "./oidc-return";

beforeEach(() => {
  vi.clearAllMocks();
  mocks.baseUrl = "https://server.example";
  mocks.storedToken = null;
  vi.unstubAllGlobals();
});

describe("parseOidcReturnUrl", () => {
  it("parses a code return", () => {
    expect(parseOidcReturnUrl("wealthfolio://oidc-callback?code=abc123")).toEqual({
      code: "abc123",
    });
  });

  it("parses an error return", () => {
    expect(parseOidcReturnUrl("wealthfolio://oidc-callback?error=oidc_forbidden")).toEqual({
      error: "oidc_forbidden",
    });
  });

  it("ignores other deep links and URLs", () => {
    expect(parseOidcReturnUrl("wealthfolio://other?code=abc")).toBeNull();
    expect(parseOidcReturnUrl("https://server.example/?oidc_code=abc")).toBeNull();
    expect(parseOidcReturnUrl("wealthfolio://oidc-callback")).toBeNull();
    expect(parseOidcReturnUrl("not a url")).toBeNull();
  });
});

describe("exchangeOidcCode", () => {
  it("posts the code and stores the returned token", async () => {
    const fetch = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ authenticated: true, expiresIn: 3600, token: "jwt-token" }),
    });
    vi.stubGlobal("fetch", fetch);
    await exchangeOidcCode("abc123");
    expect(fetch).toHaveBeenCalledWith(
      "https://server.example/api/v1/auth/oidc/code",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ code: "abc123" }),
        credentials: "omit",
      }),
    );
    expect(mocks.setToken).toHaveBeenCalledWith("jwt-token");
  });

  it("throws on a rejected code without storing a token", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false, status: 401 }));
    await expect(exchangeOidcCode("stale")).rejects.toThrow("rejected or expired");
    expect(mocks.setToken).not.toHaveBeenCalled();
  });

  it("throws when no remote server is configured", async () => {
    mocks.baseUrl = null;
    await expect(exchangeOidcCode("abc")).rejects.toThrow("No remote server");
  });
});

describe("hasStoredSessionToken", () => {
  it("reports the stored token", async () => {
    expect(await hasStoredSessionToken()).toBe(false);
    mocks.storedToken = "jwt-token";
    expect(await hasStoredSessionToken()).toBe(true);
  });
});
