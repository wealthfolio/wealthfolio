// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { profileCommand, PROFILE_STATE_TIMEOUT_MS, profileFailureKind } from "./api";

const broadcast = vi.hoisted(() => {
  const postMessage = vi.fn();
  vi.stubGlobal(
    "BroadcastChannel",
    class {
      postMessage = postMessage;
    },
  );
  return postMessage;
});
beforeEach(() => {
  broadcast.mockClear();
  tokenMocks.getRemoteSessionToken.mockReset();
  tokenMocks.getRemoteSessionToken.mockResolvedValue(null);
  tokenMocks.setRemoteSessionToken.mockReset();
});

vi.mock("@/adapters", () => ({ isWeb: true }));
vi.mock("./session", () => ({ profileScope: () => "scope" }));
const tokenMocks = vi.hoisted(() => ({
  getRemoteSessionToken: vi.fn(),
  setRemoteSessionToken: vi.fn(),
}));
vi.mock("../remote-mode/remote-session-token", () => ({
  SESSION_TOKEN_RESPONSE_HEADER: "x-wf-session-token",
  getRemoteSessionToken: tokenMocks.getRemoteSessionToken,
  setRemoteSessionToken: tokenMocks.setRemoteSessionToken,
}));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it.each(["get_profile_state", "lock_profile"])("bounds a hanging %s request", async (command) => {
  vi.useFakeTimers();
  let signal: AbortSignal | undefined;
  vi.stubGlobal(
    "fetch",
    vi.fn((_url, options: RequestInit) => {
      signal = options.signal!;
      // Fetch rejects when its signal is aborted, including while offline/hung.
      return new Promise((_resolve, reject) => {
        signal!.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")));
      });
    }),
  );
  const result = expect(profileCommand(command)).rejects.toMatchObject({ name: "AbortError" });
  await vi.advanceTimersByTimeAsync(PROFILE_STATE_TIMEOUT_MS - 1);
  expect(signal?.aborted).toBe(false);
  await vi.advanceTimersByTimeAsync(1);
  await result;
  expect(signal?.aborted).toBe(true);
  expect(vi.getTimerCount()).toBe(0);
});

it("keeps the deadline until the response body finishes", async () => {
  vi.useFakeTimers();
  vi.stubGlobal(
    "fetch",
    vi.fn((_url, options: RequestInit) =>
      Promise.resolve({
        ok: true,
        headers: new Headers(),
        json: () =>
          new Promise((_resolve, reject) => {
            options.signal!.addEventListener("abort", () =>
              reject(new DOMException("Aborted", "AbortError")),
            );
          }),
      }),
    ),
  );
  const result = expect(profileCommand("get_profile_state")).rejects.toMatchObject({
    name: "AbortError",
  });
  await vi.advanceTimersByTimeAsync(PROFILE_STATE_TIMEOUT_MS);
  await result;
});

it("clears the deadline after success and does not time out password work", async () => {
  vi.useFakeTimers();
  const fetch = vi.fn<typeof globalThis.fetch>().mockResolvedValue(new Response("null"));
  vi.stubGlobal("fetch", fetch);
  await profileCommand("get_profile_state");
  expect(vi.getTimerCount()).toBe(0);
  fetch.mockResolvedValue(new Response("null"));
  await profileCommand("unlock_profile");
  expect(fetch.mock.lastCall?.[1]?.signal).toBeUndefined();
  expect(vi.getTimerCount()).toBe(0);
});

it.each([
  "unlock_profile",
  "lock_profile",
  "create_profile",
  "delete_profile",
  "update_profile",
  "set_profile_password",
  "recover_profile_password",
])("announces successful %s to other tabs", async (command) => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("null")));
  await profileCommand(command);
  expect(broadcast).toHaveBeenCalledExactlyOnceWith("changed");
});

it.each(["get_profile_state", "profile_activity", "profile_auth_storage"])(
  "does not announce %s",
  async (command) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("null")));
    await profileCommand(command);
    expect(broadcast).not.toHaveBeenCalled();
  },
);

it("does not announce failed mutations", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(new Response("PROFILE_LOCKED", { status: 423 })),
  );
  await expect(profileCommand("unlock_profile")).rejects.toThrow("PROFILE_LOCKED");
  expect(broadcast).not.toHaveBeenCalled();
});

it.each([423, 500, 503])(
  "only treats a confirmed session rejection as revoked (HTTP %s)",
  async (status) => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("PROFILE_LOCKED", { status })));
    const error = await profileCommand("profile_activity").catch((error: unknown) => error);
    expect(profileFailureKind(error)).toBe(status === 423 ? "session" : "domain");
  },
);

it.each(["PROFILE_LOCKED", "PROFILE_STALE: session changed"])(
  "recognizes native rejection %s",
  (error) => {
    expect(profileFailureKind(error)).toBe("session");
  },
);

it.each(["Failed to fetch", "PROFILE_UNAVAILABLE", "PROFILE_ORIGIN_REJECTED"])(
  "does not revoke for %s",
  (error) => {
    expect(profileFailureKind(new Error(error))).not.toBe("session");
  },
);

it("notifies instance authentication on 401 without reporting a profile lock", async () => {
  const { setUnauthorizedHandler } = await import("@/lib/auth-token");
  const unauthorized = vi.fn();
  setUnauthorizedHandler(unauthorized);
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("Unauthorized", { status: 401 })));
  try {
    await expect(profileCommand("get_profile_state")).rejects.toThrow("PROFILE_AUTH_REQUIRED");
    expect(unauthorized).toHaveBeenCalledExactlyOnceWith("expired");
  } finally {
    setUnauthorizedHandler(null);
  }
});

it("recognizes an auth proxy HTML page but not a Cloudflare error page as sign-in", async () => {
  const fetch = vi
    .fn()
    .mockResolvedValue(
      new Response("<html>Sign in</html>", { headers: { "Content-Type": "text/html" } }),
    );
  vi.stubGlobal("fetch", fetch);
  await expect(profileCommand("get_profile_state")).rejects.toThrow("PROFILE_AUTH_REQUIRED");
  fetch.mockResolvedValue(
    new Response("<html>Timeout</html>", { status: 524, headers: { "Content-Type": "text/html" } }),
  );
  await expect(profileCommand("get_profile_state")).rejects.not.toThrow("PROFILE_AUTH_REQUIRED");
});

it("notifies proxy navigation consistently without treating it as confirmed expiry", async () => {
  const { setUnauthorizedHandler } = await import("@/lib/auth-token");
  const unauthorized = vi.fn();
  setUnauthorizedHandler(unauthorized);
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValue(
        new Response("<html>Sign in</html>", { headers: { "Content-Type": "text/html" } }),
      ),
  );
  try {
    await expect(profileCommand("get_profile_state")).rejects.toThrow("PROFILE_AUTH_REQUIRED");
    expect(unauthorized).toHaveBeenCalledExactlyOnceWith("signIn");
  } finally {
    setUnauthorizedHandler(null);
  }
});

it("shares the document's first state read with calls that overlap it", async () => {
  vi.resetModules();
  const { profileCommand: freshProfileCommand } = await import("./api");
  let answer: (response: Response) => void = () => undefined;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
    .mockImplementation(() => Promise.resolve(new Response('{"later":true}')));
  vi.stubGlobal("fetch", fetch);

  const first = freshProfileCommand("get_profile_state");
  const overlapping = freshProfileCommand("get_profile_state");
  answer(new Response('{"first":true}'));
  await expect(first).resolves.toEqual({ first: true });
  await expect(overlapping).resolves.toEqual({ first: true });
  expect(fetch).toHaveBeenCalledTimes(1);

  // Later reads must not reuse an answer from before a profile change.
  await expect(freshProfileCommand("get_profile_state")).resolves.toEqual({ later: true });
  expect(fetch).toHaveBeenCalledTimes(2);
});

it("shares the retries that overlap after a failed first state read", async () => {
  vi.resetModules();
  const { profileCommand: freshProfileCommand } = await import("./api");
  let answer: (response: Response) => void = () => undefined;
  const fetch = vi
    .fn<typeof globalThis.fetch>()
    // Offline: the request never reached the server, so no browser cookie was set.
    .mockRejectedValueOnce(new TypeError("Failed to fetch"))
    .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
  vi.stubGlobal("fetch", fetch);

  await expect(freshProfileCommand("get_profile_state")).rejects.toThrow("Failed to fetch");
  const retry = freshProfileCommand("get_profile_state");
  const overlapping = freshProfileCommand("get_profile_state");
  answer(new Response('{"retried":true}'));
  await expect(retry).resolves.toEqual({ retried: true });
  await expect(overlapping).resolves.toEqual({ retried: true });
  expect(fetch).toHaveBeenCalledTimes(2);
});

it("attaches the stored Bearer token to profile commands and stores a refresh", async () => {
  tokenMocks.getRemoteSessionToken.mockResolvedValue("tok-old");
  const fetch = vi
    .fn()
    .mockResolvedValue(new Response("null", { headers: { "x-wf-session-token": "tok-new" } }));
  vi.stubGlobal("fetch", fetch);
  await profileCommand("get_profile_state");
  const headers = fetch.mock.calls[0][1].headers as Record<string, string>;
  expect(headers.Authorization).toBe("Bearer tok-old");
  expect(tokenMocks.setRemoteSessionToken).toHaveBeenCalledWith("tok-new", {
    origin: null,
    previousToken: "tok-old",
  });
});

it("sends no Authorization header on profile commands without a stored token", async () => {
  const fetch = vi.fn().mockResolvedValue(new Response("null"));
  vi.stubGlobal("fetch", fetch);
  await profileCommand("get_profile_state");
  const headers = fetch.mock.calls[0][1].headers as Record<string, string>;
  expect(headers.Authorization).toBeUndefined();
  expect(tokenMocks.setRemoteSessionToken).not.toHaveBeenCalled();
});
