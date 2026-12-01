// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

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
  });

  it("returns null without touching the store outside the Tauri shell", async () => {
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    expect(mocks.invoke).not.toHaveBeenCalled();
  });

  it("loads the stored token once and caches it", async () => {
    setTauriShell(true);
    mocks.invoke.mockResolvedValueOnce("tok-abc");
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

  it("set persists and caches; clear forgets without re-reading", async () => {
    setTauriShell(true);
    mocks.invoke.mockResolvedValueOnce("tok-old");
    const mod = await import("./remote-session-token");
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-old");
    await mod.setRemoteSessionToken("tok-new");
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_mode_session_token", {
      token: "tok-new",
    });
    await expect(mod.getRemoteSessionToken()).resolves.toBe("tok-new");
    await mod.clearRemoteSessionToken();
    expect(mocks.invoke).toHaveBeenCalledWith("clear_remote_mode_session_token");
    await expect(mod.getRemoteSessionToken()).resolves.toBeNull();
    // No further store read: the cleared state is cached.
    expect(mocks.invoke).toHaveBeenCalledTimes(3);
  });
});
