import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  baseUrl: "https://server.example" as string | null,
  invoke: vi.fn(),
  setToken: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../../adapters/web/remote-base-url", () => ({
  getRemoteBaseUrl: () => mocks.baseUrl,
}));
vi.mock("./remote-session-token", () => ({ setRemoteSessionToken: mocks.setToken }));

import {
  cancelRemoteOidc,
  finishRemoteOidc,
  parseOidcReturnUrl,
  startRemoteOidc,
} from "./oidc-return";

beforeEach(() => {
  vi.resetAllMocks();
  vi.unstubAllGlobals();
  cancelRemoteOidc();
  mocks.baseUrl = "https://server.example";
  mocks.invoke.mockResolvedValueOnce(["verifier", "challenge"]);
});

describe("parseOidcReturnUrl", () => {
  it("parses a code or error with a state", () => {
    expect(parseOidcReturnUrl("wealthfolio://oidc-callback?code=abc123&state=challenge")).toEqual({
      code: "abc123",
      state: "challenge",
    });
    expect(
      parseOidcReturnUrl("wealthfolio://oidc-callback?error=oidc_forbidden&state=challenge"),
    ).toEqual({
      error: "oidc_forbidden",
      state: "challenge",
    });
  });

  it("ignores unrelated and unbound links", () => {
    expect(parseOidcReturnUrl("wealthfolio://other?code=abc&state=challenge")).toBeNull();
    expect(parseOidcReturnUrl("https://server.example/?oidc_code=abc")).toBeNull();
    expect(parseOidcReturnUrl("wealthfolio://oidc-callback?code=abc")).toBeNull();
    expect(parseOidcReturnUrl("not a url")).toBeNull();
  });
});

describe("native OIDC handoff", () => {
  it("opens the external browser and redeems a matching callback once", async () => {
    const fetch = vi.fn().mockResolvedValue(new Response('{"token":"jwt-token"}'));
    vi.stubGlobal("fetch", fetch);
    await startRemoteOidc();
    expect(mocks.invoke).toHaveBeenCalledWith("open_external_url", {
      url: "https://server.example/api/v1/auth/oidc/login?token_session=1&handoff_challenge=challenge",
    });

    const callback = { state: "challenge", code: "abc123" };
    await expect(finishRemoteOidc(callback)).resolves.toEqual({ signedIn: true });
    await expect(finishRemoteOidc(callback)).resolves.toBeNull();
    expect(fetch).toHaveBeenCalledExactlyOnceWith(
      "https://server.example/api/v1/auth/oidc/code",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({ code: "abc123", verifier: "verifier" }),
        credentials: "omit",
      }),
    );
    expect(mocks.setToken).toHaveBeenCalledExactlyOnceWith("jwt-token");
  });

  it("ignores a callback without a matching attempt and after a server change", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    await expect(finishRemoteOidc({ state: "challenge", code: "abc" })).resolves.toBeNull();
    await startRemoteOidc();
    await expect(finishRemoteOidc({ state: "other", code: "abc" })).resolves.toBeNull();
    mocks.baseUrl = "https://other.example";
    await expect(finishRemoteOidc({ state: "challenge", code: "abc" })).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("surfaces a rejected code without storing a token", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 401 })));
    await startRemoteOidc();
    await expect(finishRemoteOidc({ state: "challenge", code: "stale" })).resolves.toEqual({
      error: "oidc_exchange_failed",
    });
    expect(mocks.setToken).not.toHaveBeenCalled();
  });
});
