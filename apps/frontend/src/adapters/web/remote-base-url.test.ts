import { afterEach, describe, expect, it, vi } from "vitest";
import {
  clearRemoteBaseUrl,
  fetchCredentials,
  getRemoteBaseUrl,
  isLoopbackOrLanHostname,
  isPublicHttpUrl,
  isRemoteMode,
  normalizeRemoteBaseUrl,
  requiresInsecureOriginConfirm,
  resolveApiUrl,
  resolveApiUrlForFetch,
  setRemoteBaseUrl,
  validateRemoteServer,
} from "./remote-base-url";

afterEach(() => {
  clearRemoteBaseUrl();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("normalizeRemoteBaseUrl", () => {
  it("accepts a bare host and defaults to https", () => {
    expect(normalizeRemoteBaseUrl("wealth.example.com")).toEqual({
      ok: true,
      url: "https://wealth.example.com",
    });
  });

  it("keeps an explicit port and drops a trailing slash", () => {
    expect(normalizeRemoteBaseUrl("https://wealth.example.com:8088/")).toEqual({
      ok: true,
      url: "https://wealth.example.com:8088",
    });
  });

  it("keeps http loopback origins for the confirm flow", () => {
    expect(normalizeRemoteBaseUrl("http://127.0.0.1:8088")).toEqual({
      ok: true,
      url: "http://127.0.0.1:8088",
    });
  });

  it.each([
    ["", "Enter a server URL."],
    ["not a url $$", "That URL could not be understood."],
    ["ftp://wealth.example.com", "Use an http:// or https:// server URL."],
    [
      "https://user:pass@wealth.example.com",
      "Do not put a username or password in the server URL.",
    ],
    ["https://wealth.example.com/app", "Use just the server address, without a path."],
    ["https://wealth.example.com/?x=1", "Use just the server address, without a path or query."],
  ])("rejects %s", (input, error) => {
    expect(normalizeRemoteBaseUrl(input)).toEqual({ ok: false, error });
  });
});

describe("isLoopbackOrLanHostname", () => {
  it.each([
    ["localhost", true],
    ["app.localhost", true],
    ["127.0.0.1", true],
    ["127.5.6.7", true],
    ["::1", true],
    ["[::1]", true],
    ["10.0.0.5", true],
    ["172.16.0.1", true],
    ["172.31.255.255", true],
    ["192.168.1.1", true],
  ])("%s is loopback/LAN", (host, expected) => {
    expect(isLoopbackOrLanHostname(host)).toBe(expected);
  });

  it.each([
    ["wealth.example.com", false],
    ["172.15.0.1", false],
    ["172.32.0.1", false],
    ["192.169.1.1", false],
    ["8.8.8.8", false],
    ["::2", false],
  ])("%s is not loopback/LAN", (host, expected) => {
    expect(isLoopbackOrLanHostname(host)).toBe(expected);
  });
});

describe("requiresInsecureOriginConfirm / isPublicHttpUrl", () => {
  it("asks to confirm http loopback/LAN only", () => {
    expect(requiresInsecureOriginConfirm("http://192.168.1.10:8088")).toBe(true);
    expect(requiresInsecureOriginConfirm("https://192.168.1.10:8088")).toBe(false);
    expect(requiresInsecureOriginConfirm("http://wealth.example.com")).toBe(false);
  });

  it("flags public http as never allowed", () => {
    expect(isPublicHttpUrl("http://wealth.example.com")).toBe(true);
    expect(isPublicHttpUrl("http://192.168.1.10")).toBe(false);
    expect(isPublicHttpUrl("http://[::1]:8088")).toBe(false);
    expect(isPublicHttpUrl("https://wealth.example.com")).toBe(false);
  });
});

describe("remote base URL state", () => {
  it("is same-origin by default", () => {
    expect(getRemoteBaseUrl()).toBeNull();
    expect(isRemoteMode()).toBe(false);
    expect(resolveApiUrl("/api/v1/accounts")).toBe("/api/v1/accounts");
    expect(fetchCredentials()).toBe("same-origin");
  });

  it("resolves relative paths against the base and sends credentials cross-origin", () => {
    setRemoteBaseUrl("https://wealth.example.com");
    expect(getRemoteBaseUrl()).toBe("https://wealth.example.com");
    expect(isRemoteMode()).toBe(true);
    expect(resolveApiUrl("/api/v1/accounts")).toBe("https://wealth.example.com/api/v1/accounts");
    expect(resolveApiUrl("api/v1/accounts")).toBe("https://wealth.example.com/api/v1/accounts");
    expect(resolveApiUrl("https://other.example.com/api/v1/accounts")).toBe(
      "https://other.example.com/api/v1/accounts",
    );
    expect(fetchCredentials()).toBe("include");
  });

  it("ignores an invalid base and stays same-origin", () => {
    setRemoteBaseUrl("https://user:pass@wealth.example.com");
    expect(getRemoteBaseUrl()).toBeNull();
    expect(isRemoteMode()).toBe(false);
  });

  it("rejects a stored public http origin and stays same-origin", () => {
    setRemoteBaseUrl("http://wealth.example.com");
    expect(getRemoteBaseUrl()).toBeNull();
    expect(isRemoteMode()).toBe(false);
    // Loopback http is still allowed (with the confirm flow upstream).
    setRemoteBaseUrl("http://127.0.0.1:8088");
    expect(getRemoteBaseUrl()).toBe("http://127.0.0.1:8088");
  });

  it("resolves fetch inputs the same way", () => {
    setRemoteBaseUrl("https://wealth.example.com");
    expect(resolveApiUrlForFetch("/api/v1/auth/status")).toBe(
      "https://wealth.example.com/api/v1/auth/status",
    );
    expect(resolveApiUrlForFetch(new URL("https://wealth.example.com/api/v1/auth/status"))).toBe(
      "https://wealth.example.com/api/v1/auth/status",
    );
  });

  it("clears back to same-origin", () => {
    setRemoteBaseUrl("https://wealth.example.com");
    clearRemoteBaseUrl();
    expect(getRemoteBaseUrl()).toBeNull();
    expect(resolveApiUrl("/api/v1/accounts")).toBe("/api/v1/accounts");
  });
});

describe("validateRemoteServer", () => {
  it("accepts a server whose healthz and auth/status answer", async () => {
    const fetchMock = vi.fn(async (url: string) => {
      if (url.endsWith("/api/v1/healthz")) return new Response("OK", { status: 200 });
      return new Response(JSON.stringify({ requiresPassword: true, oidcEnabled: false }), {
        status: 200,
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(validateRemoteServer("https://wealth.example.com")).resolves.toEqual({
      requiresPassword: true,
      oidcEnabled: false,
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(fetchMock).toHaveBeenCalledWith(
      "https://wealth.example.com/api/v1/healthz",
      expect.objectContaining({ credentials: "omit", redirect: "manual" }),
    );
    expect(fetchMock).toHaveBeenCalledWith(
      "https://wealth.example.com/api/v1/auth/status",
      expect.objectContaining({ credentials: "omit", redirect: "manual" }),
    );
  });

  it("rejects when healthz fails", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("nope", { status: 404 })),
    );

    await expect(validateRemoteServer("https://wealth.example.com")).rejects.toThrow(
      "did not answer as a Wealthfolio server",
    );
  });

  it("rejects when auth/status is not the Wealthfolio shape", async () => {
    const fetchMock = vi.fn(async (url: string) => {
      if (url.endsWith("/api/v1/healthz")) return new Response("OK", { status: 200 });
      return new Response(JSON.stringify({ hello: "world" }), { status: 200 });
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(validateRemoteServer("https://wealth.example.com")).rejects.toThrow(
      "did not answer as a Wealthfolio server",
    );
  });

  it("rejects when the server cannot be reached", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Promise.reject(new TypeError("offline"))),
    );

    await expect(validateRemoteServer("https://wealth.example.com")).rejects.toThrow(
      "Could not reach that server",
    );
  });

  it("gives each probe fetch its own timeout signal", async () => {
    const signals: unknown[] = [];
    const fetchMock = vi.fn(async (url: string, init?: { signal?: unknown }) => {
      signals.push(init?.signal);
      if (url.endsWith("/api/v1/healthz")) return new Response("OK", { status: 200 });
      return new Response(JSON.stringify({ requiresPassword: true, oidcEnabled: false }), {
        status: 200,
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    await validateRemoteServer("https://wealth.example.com");
    expect(signals).toHaveLength(2);
    // A single shared timeout would leave auth/status with whatever a slow
    // healthz had left; each fetch gets a fresh 10 s budget instead.
    expect(signals[0]).not.toBe(signals[1]);
  });
});
