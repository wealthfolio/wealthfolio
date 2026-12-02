// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  origin: "https://server.example",
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("../../adapters/web/remote-base-url", () => ({
  getRemoteBaseUrl: () => mocks.origin,
}));

const session = (token: string) => JSON.stringify({ origin: mocks.origin, token });

function setTauriShell(on: boolean): void {
  if (on) {
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      value: {},
      configurable: true,
    });
  } else {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  }
}

describe("remote session token", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.resetAllMocks();
    setTauriShell(false);
    mocks.origin = "https://server.example";
  });

  it("returns null without touching the store outside the Tauri shell", async () => {
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    expect(mocks.invoke).not.toHaveBeenCalled();
  });

  it("loads the stored token once and caches it", async () => {
    setTauriShell(true);
    mocks.invoke.mockResolvedValueOnce(session("tok-abc"));
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-abc");
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-abc");
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    expect(mocks.invoke).toHaveBeenCalledWith("get_remote_mode_session_token");
  });

  it("returns null when the store has no token", async () => {
    setTauriShell(true);
    mocks.invoke.mockResolvedValueOnce(null);
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
  });

  it("returns null when the store read fails", async () => {
    setTauriShell(true);
    mocks.invoke.mockRejectedValueOnce(new Error("no store"));
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
  });

  it("retries the store read after a transient failure instead of caching no session", async () => {
    setTauriShell(true);
    mocks.invoke
      .mockRejectedValueOnce(new Error("keychain busy"))
      .mockResolvedValueOnce(session("tok-after-retry"));
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-after-retry");
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
  });

  it("reports whether the token is present, absent, or still unknown", async () => {
    setTauriShell(true);
    // Failed read: unknown, and the next call retries the store.
    mocks.invoke.mockRejectedValueOnce(new Error("no store"));
    let mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    expect(mod.remoteSessionTokenState()).toBe("unknown");
    mocks.invoke.mockResolvedValueOnce(session("tok-abc"));
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-abc");
    expect(mod.remoteSessionTokenState()).toBe("present");

    // No stored session: absent.
    vi.resetModules();
    mocks.invoke.mockResolvedValueOnce(null);
    mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    expect(mod.remoteSessionTokenState()).toBe("absent");
  });

  it("set persists and caches; clear forgets without re-reading", async () => {
    setTauriShell(true);
    mocks.invoke.mockResolvedValueOnce(session("tok-old"));
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-old");
    await mod.setRemoteSessionToken("tok-new");
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_mode_session_token", {
      token: session("tok-new"),
    });
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-new");
    await mod.clearRemoteSessionToken();
    expect(mocks.invoke).toHaveBeenCalledWith("clear_remote_mode_session_token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    // No further store read: the cleared state is cached.
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
  });

  it("ignores a token for a different server and legacy unscoped tokens", async () => {
    setTauriShell(true);
    mocks.invoke
      .mockResolvedValueOnce(session("other-token"))
      .mockResolvedValueOnce("legacy-token");
    mocks.origin = "https://other.example";
    await expect(
      (await import("./remote-session-token")).getRemoteSessionToken(),
    ).resolves.toBeNull();
    vi.resetModules();
    await expect(
      (await import("./remote-session-token")).getRemoteSessionToken(),
    ).resolves.toBeNull();
  });

  it("rejects a refresh after logout and orders keychain writes", async () => {
    setTauriShell(true);
    let finishWrite!: () => void;
    mocks.invoke.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finishWrite = resolve;
        }),
    );
    const mod = await import("./remote-session-token");
    const writing = mod.setRemoteSessionToken("initial");
    await Promise.resolve();
    const clearing = mod.clearRemoteSessionToken();
    await mod.setRemoteSessionToken("late-refresh", {
      origin: mocks.origin,
      previousToken: "initial",
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    finishWrite();
    await Promise.all([writing, clearing]);
    expect(mocks.invoke).toHaveBeenLastCalledWith("clear_remote_mode_session_token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
  });
});
